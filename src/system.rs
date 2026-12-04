use serde_json::{json, Value};
use std::{
    ffi::CString,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tokio::{io::AsyncReadExt, process::Command, task::JoinSet};

pub type Result<T> = std::result::Result<T, String>;

pub struct ContainerImageRef {
    pub container_id: String,
    pub image_id: String,
    pub name: String,
    pub status: String,
}

fn parse_container_image_ref(line: &str) -> Result<ContainerImageRef> {
    let fields: Vec<_> = line.split('|').collect();
    if fields.len() != 4
        || fields[0].len() != 64
        || !fields[0].chars().all(|c| c.is_ascii_hexdigit())
        || fields[1].trim_start_matches("sha256:").len() != 64
        || !fields[1].trim_start_matches("sha256:").chars().all(|c| c.is_ascii_hexdigit())
        || fields[2].is_empty()
        || fields[3].is_empty()
    {
        return Err("Référence d’image Docker impossible à interpréter".into());
    }
    Ok(ContainerImageRef {
        container_id: fields[0].to_owned(),
        image_id: fields[1].trim_start_matches("sha256:").to_owned(),
        name: fields[2].trim_start_matches('/').to_owned(),
        status: fields[3].to_owned(),
    })
}

pub async fn container_image_references() -> Result<Vec<ContainerImageRef>> {
    let ids = run("docker", &["ps", "-a", "-q", "--no-trunc"], 30).await?;
    let ids: Vec<_> = ids.lines().filter(|id| !id.is_empty()).collect();
    let mut references = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(100) {
        let mut args = vec!["inspect", "--type", "container", "--format", "{{.Id}}|{{.Image}}|{{.Name}}|{{.State.Status}}"];
        args.extend_from_slice(chunk);
        let output = run("docker", &args, 30).await?;
        for line in output.lines() {
            references.push(parse_container_image_ref(line)?);
        }
        if output.lines().count() != chunk.len() {
            return Err("Inventaire des références Docker incomplet".into());
        }
    }
    Ok(references)
}

// No shell, bounded output, explicit timeout, child killed on cancellation.
pub async fn run(program: &str, args: &[&str], seconds: u64) -> Result<String> {
    let (out, error) = capture(program, args, seconds).await?;
    match error {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

async fn capture(program: &str, args: &[&str], seconds: u64) -> Result<(String, Option<String>)> {
    let mut child = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    let mut stdout = child.stdout.take().unwrap().take(4 * 1024 * 1024);
    let mut stderr = child.stderr.take().unwrap().take(256 * 1024);
    let operation = async {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let (status, a, b) = tokio::join!(
            child.wait(),
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err)
        );
        a.map_err(|e| e.to_string())?;
        b.map_err(|e| e.to_string())?;
        let status = status.map_err(|e| e.to_string())?;
        let error = if !status.success() {
            Some(format!(
                "{program}: {}",
                String::from_utf8_lossy(&err)
                    .chars()
                    .take(2000)
                    .collect::<String>()
            ))
        } else {
            None
        };
        Ok((String::from_utf8_lossy(&out).trim().to_owned(), error))
    };
    match tokio::time::timeout(Duration::from_secs(seconds), operation).await {
        Ok(result) => result,
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(format!(
                "{program}: délai dépassé ({seconds}s), résultat potentiellement partiel"
            ))
        }
    }
}

pub fn disk(root: &str) -> Result<Value> {
    let path = CString::new(root).map_err(|e| e.to_string())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let stat = unsafe { stat.assume_init() };
    let total = stat.f_blocks.saturating_mul(stat.f_frsize);
    let used = (stat.f_blocks - stat.f_bfree).saturating_mul(stat.f_frsize);
    let free = stat.f_bavail.saturating_mul(stat.f_frsize);
    let denominator = used + free;
    Ok(
        json!({"total":total,"used":used,"free":free,"reserved":(stat.f_bfree-stat.f_bavail)*stat.f_frsize,
        "use_percent": if denominator>0 {used as f64 * 100.0 / denominator as f64} else {0.0},
        "inodes_total":stat.f_files,"inodes_free":stat.f_favail}),
    )
}

pub fn size(s: &str) -> u64 {
    let token = s.split_whitespace().next().unwrap_or("");
    let split = token
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(token.len());
    let (n, u) = token.split_at(split);
    let factor: f64 = match u.to_ascii_uppercase().as_str() {
        "B" | "" => 1.0,
        "K" | "KB" => 1e3,
        "M" | "MB" => 1e6,
        "G" | "GB" => 1e9,
        "T" | "TB" => 1e12,
        "KIB" => 1024.0,
        "MIB" => 1048576.0,
        "GIB" => 1073741824.0,
        _ => return 0,
    };
    n.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| (v * factor) as u64)
        .unwrap_or(0)
}

pub fn lines_json(s: &str) -> Result<Vec<Value>> {
    s.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).map_err(|e| e.to_string()))
        .collect()
}

fn system_backup_kind(name: &str) -> Option<(&'static str, &'static str)> {
    for (stem, project, label) in [
        ("dpkg.status", "Système dpkg", "Sauvegarde de la base des paquets"),
        ("dpkg.arch", "Système dpkg", "Sauvegarde des architectures dpkg"),
        ("dpkg.diversions", "Système dpkg", "Sauvegarde des diversions dpkg"),
        ("dpkg.statoverride", "Système dpkg", "Sauvegarde des permissions dpkg"),
        ("apt.extended_states", "Système APT", "Sauvegarde de l’état APT"),
        ("alternatives.tar", "Système alternatives", "Sauvegarde des alternatives système"),
    ] {
        let Some(suffix) = name.strip_prefix(stem).and_then(|s| s.strip_prefix('.')) else { continue };
        if suffix == "0" || suffix.strip_suffix(".gz").is_some_and(|number| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) && number.parse::<u8>().is_ok_and(|n| n > 0 && n <= 99)) {
            return Some((project, label));
        }
    }
    None
}

fn backup_location(root: &str, target: &str) -> Result<(PathBuf, PathBuf, &'static str, &'static str)> {
    let parts: Vec<&str> = target.split('/').collect();
    match parts.as_slice() {
        ["", "var", "backups", "ade", group, "dossiers.tar.zst"]
            if group.strip_prefix("anciens-dossiers-").is_some_and(|suffix| !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) =>
        {
            Ok((PathBuf::from("/cleanup/system-backups"), PathBuf::from("ade").join(*group).join("dossiers.tar.zst"), "ADE", "Archive des anciens dossiers"))
        }
        ["", "var", "backups", name] if system_backup_kind(name).is_some() => {
            let (project, label) = system_backup_kind(name).unwrap();
            Ok((PathBuf::from("/cleanup/system-backups"), PathBuf::from(*name), project, label))
        }
        ["", "backups", name]
            if name.strip_prefix("ade-backup-").and_then(|s| s.strip_suffix(".tar.gz")).is_some_and(|stamp| stamp.len() == 15 && stamp.chars().enumerate().all(|(i, c)| if i == 8 { c == '-' } else { c.is_ascii_digit() })) =>
        {
            Ok((PathBuf::from("/cleanup/ade-archives"), PathBuf::from(*name), "ADE", "Sauvegarde des données ADE"))
        }
        ["", "root", ".omniroute", "db_backups", name]
            if name.starts_with("db_") && name.ends_with("_pre-migration.sqlite") && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) =>
        {
            Ok((Path::new(root).join("root"), PathBuf::from(".omniroute/db_backups").join(*name), "Omniroute", "Sauvegarde de la base avant migration"))
        }
        ["", "data", "disk_monitor.pre-rust-v2.db"] => Ok((PathBuf::from("/data"), PathBuf::from("disk_monitor.pre-rust-v2.db"), "Disk Monitor", "Sauvegarde de la base avant migration")),
        _ => Err("Fichier hors des sauvegardes autorisées".into()),
    }
}

pub fn inspect_backup(root: &str, target: &str) -> Result<Value> {
    use std::os::unix::fs::MetadataExt;
    let (base, relative, project, label) = backup_location(root, target)?;
    let base_metadata = std::fs::symlink_metadata(&base).map_err(|e| e.to_string())?;
    if !base_metadata.is_dir() || base_metadata.file_type().is_symlink() {
        return Err("Dossier des sauvegardes invalide".into());
    }
    let base_canonical = std::fs::canonicalize(&base).map_err(|e| e.to_string())?;
    let parent = base.join(relative.parent().unwrap_or_else(|| Path::new("")));
    let parent_canonical = std::fs::canonicalize(parent).map_err(|e| e.to_string())?;
    if !parent_canonical.starts_with(&base_canonical) {
        return Err("La sauvegarde sort de son dossier autorisé".into());
    }
    let metadata = std::fs::symlink_metadata(base.join(&relative)).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.nlink() != 1 {
        return Err("La sauvegarde n’est pas un fichier ordinaire indépendant".into());
    }
    Ok(json!({"path":target,"project":project,"label":label,"system":target.starts_with("/var/backups/") && !target.starts_with("/var/backups/ade/"),"latest":target.ends_with(".0"),"bytes":metadata.len(),"modified":metadata.mtime(),"modified_ns":metadata.mtime_nsec(),"inode":metadata.ino(),"device":metadata.dev()}))
}

pub fn backup_inventory(root: &str) -> Value {
    let mut targets = vec!["/data/disk_monitor.pre-rust-v2.db".to_owned()];
    if let Ok(entries) = std::fs::read_dir("/cleanup/system-backups") {
        for entry in entries.take(100).flatten() {
            let file_name = entry.file_name();
            if let Some(name) = file_name.to_str() {
                targets.push(format!("/var/backups/{name}"));
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir("/cleanup/system-backups/ade") {
        for entry in entries.take(100).flatten() {
            let file_name = entry.file_name();
            if let Some(name) = file_name.to_str() {
                targets.push(format!("/var/backups/ade/{name}/dossiers.tar.zst"));
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir("/cleanup/ade-archives") {
        for entry in entries.take(100).flatten() {
            let file_name = entry.file_name();
            if let Some(name) = file_name.to_str() {
                targets.push(format!("/backups/{name}"));
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(Path::new(root).join("root/.omniroute/db_backups")) {
        for entry in entries.take(100).flatten() {
            let file_name = entry.file_name();
            if let Some(name) = file_name.to_str() {
                targets.push(format!("/root/.omniroute/db_backups/{name}"));
            }
        }
    }
    let mut rows: Vec<Value> = targets.into_iter().filter_map(|target| inspect_backup(root, &target).ok()).collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row["bytes"].as_u64().unwrap_or(0)));
    rows.truncate(100);
    json!(rows)
}

pub fn remove_backup(root: &str, target: &str) -> Result<String> {
    use cap_std::{ambient_authority, fs::Dir};
    let snapshot = inspect_backup(root, target)?;
    let (base, relative, _, _) = backup_location(root, target)?;
    let dir = Dir::open_ambient_dir(&base, ambient_authority()).map_err(|e| e.to_string())?;
    dir.remove_file(&relative).map_err(|e| e.to_string())?;
    Ok(json!({"path":target,"bytes":snapshot["bytes"],"message":"Sauvegarde supprimée"}).to_string())
}

pub async fn builders() -> Result<Vec<String>> {
    let output = run("docker", &["buildx", "ls", "--format", "json"], 25).await?;
    let mut names = Vec::new();
    for v in lines_json(&output)? {
        let Some(name) = v["Name"].as_str() else {
            continue;
        };
        let local = v["Nodes"].as_array().is_some_and(|nodes| {
            !nodes.is_empty()
                && nodes.iter().all(|node| {
                    matches!(
                        node["Endpoint"].as_str(),
                        Some("default" | "unix:///var/run/docker.sock")
                    )
                })
        });
        if local
            && !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    names.dedup();
    Ok(names)
}

pub async fn stats(root: &str) -> Result<Value> {
    let mut stats = disk(root)?;
    let output = run("docker", &["system", "df", "--format", "json"], 60).await;
    stats["docker"] = match output {
        Ok(s) => json!({"summary":lines_json(&s)?}),
        Err(e) => json!({"error":e}),
    };
    Ok(stats)
}

pub async fn analysis(root: &str) -> Value {
    let docker = async {
        let (c, v, i, references) = tokio::join!(
            run(
                "docker",
                &["ps", "-a", "--size", "--no-trunc", "--format", "json"],
                30
            ),
            run(
                "docker",
                &[
                    "volume",
                    "ls",
                    "--filter",
                    "dangling=true",
                    "--format",
                    "json"
                ],
                30
            ),
            run(
                "docker",
                &[
                    "image",
                    "ls",
                    "--filter",
                    "dangling=true",
                    "--no-trunc",
                    "--format",
                    "json"
                ],
                30
            ),
            container_image_references()
        );
        let containers = c.and_then(|s| lines_json(&s)).map_or_else(|e| json!({"error":e}), |mut rows| {
            for row in &mut rows {
                row["size_bytes"] = json!(size(row["Size"].as_str().unwrap_or("")));
            }
            json!(rows)
        });
        let volumes = match v.and_then(|s| lines_json(&s)) {
            Ok(rows) => {
                let mut tasks = JoinSet::new();
                for mut row in rows {
                    let root = root.to_owned();
                    tasks.spawn(async move {
                        let name = row["Name"].as_str().unwrap_or("").to_owned();
                        let safe = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
                        let bytes = if safe {
                            let mountpoint = row["Mountpoint"].as_str().filter(|p| p.starts_with('/')).map(str::to_owned)
                                .unwrap_or_else(|| format!("/var/lib/docker/volumes/{name}/_data"));
                            let path = format!("{}{}", root.trim_end_matches('/'), mountpoint);
                            run("du", &["-x", "-B1", "--summarize", "--", &path], 15).await.ok()
                                .and_then(|out| out.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0)
                        } else { 0 };
                        row["size_bytes"] = json!(bytes);
                        row
                    });
                }
                let mut measured = Vec::new();
                while let Some(result) = tasks.join_next().await {
                    if let Ok(row) = result { measured.push(row); }
                }
                json!(measured)
            }
            Err(e) => json!({"error":e}),
        };
        json!({"containers":containers,
            "unattached_volumes":volumes,
            "dangling_images":i.and_then(|s|lines_json(&s)).map_or_else(|e|json!({"error":e}),|mut rows|{
                for row in &mut rows {
                    row["size_bytes"] = json!(size(row["Size"].as_str().unwrap_or("")));
                    let id = row["ID"].as_str().unwrap_or("").trim_start_matches("sha256:").to_owned();
                    match &references {
                        Ok(refs) => {
                            row["usage_known"] = json!(true);
                            row["used_by"] = json!(refs.iter().filter(|r| r.image_id == id).map(|r| json!({"id":r.container_id,"name":r.name,"status":r.status})).collect::<Vec<_>>());
                        }
                        Err(error) => {
                            row["usage_known"] = json!(false);
                            row["usage_error"] = json!(error);
                        }
                    }
                }
                json!(rows)
            })})
    };
    let cache = async {
        let mut result = Vec::new();
        match builders().await {
            Ok(names) => {
                for name in names {
                    let value = match run(
                        "docker",
                        &["buildx", "du", "--builder", &name, "--format", "json"],
                        60,
                    )
                    .await
                    {
                        Ok(s) => match lines_json(&s) {
                            Ok(records) => {
                                let reclaimable: u64 = records
                                    .iter()
                                    .filter(|r| r["Reclaimable"] == true && r["Shared"] != true)
                                    .map(|r| size(r["Size"].as_str().unwrap_or("")))
                                    .sum();
                                json!({"builder":name,"reclaimable_unshared_bytes":reclaimable,"records":records})
                            }
                            Err(e) => json!({"builder":name,"error":e}),
                        },
                        Err(e) => json!({"builder":name,"error":e}),
                    };
                    result.push(value);
                }
            }
            Err(e) => result.push(json!({"error":e})),
        }
        result
    };
    let directories = async {
        let mut result = Vec::new();
        let mut warnings = Vec::new();
        for dir in ["/tmp", "/opt", "/root", "/var/lib", "/var/log"] {
            let path = format!("{}{dir}", root.trim_end_matches('/'));
            match capture("du", &["-x", "-B1", "--max-depth=1", &path], 60).await {
                Ok((out, error)) => {
                    if let Some(ref error) = error {
                        warnings.push(json!({"path":dir,"error":error}));
                    }
                    for line in out.lines() {
                        if let Some((bytes, path)) = line.split_once('\t') {
                            result.push(json!({"path":path.strip_prefix(root.trim_end_matches('/')).unwrap_or(path),"bytes":bytes.parse::<u64>().unwrap_or(0),"partial":error.is_some()}));
                        }
                    }
                }
                Err(e) => warnings.push(json!({"path":dir,"error":e})),
            }
        }
        result.sort_by_key(|v| std::cmp::Reverse(v["bytes"].as_u64().unwrap_or(0)));
        result.truncate(40);
        result.extend(warnings);
        result
    };
    let (docker, builders, directories) = tokio::join!(docker, cache, directories);
    let backups = backup_inventory(root);
    json!({"docker":docker,"builders":builders,"directories":directories,"backups":backups,
        "note":"Les tailles Docker partagent des couches : ne pas additionner aveuglément. Un volume sans conteneur peut contenir des données importantes. Les tags de projet reposent sur les labels Compose disponibles ; l’usage par un fichier de configuration hors Docker ne peut pas être confirmé. Les sauvegardes système proposées sont petites, mais leur suppression retire un point de restauration ; certaines seront recréées par les tâches système. Les répertoires signalés par une erreur ont une mesure partielle : leur taille affichée est un minimum."})
}

pub fn remove_scanned_directory(root: &str, target: &str) -> Result<String> {
    use cap_std::{ambient_authority, fs::Dir};
    use std::path::{Component, Path};

    let target_path = Path::new(target);
    let relative = target_path
        .strip_prefix("/")
        .map_err(|_| "Chemin de dossier invalide".to_owned())?;
    let parts: Vec<_> = relative.components().collect();
    let allowed = match parts.as_slice() {
        [Component::Normal(root), Component::Normal(name)] => {
            let root = root.to_str().unwrap_or("");
            let name = name.to_str().unwrap_or("");
            ((root == "tmp") || (root == "root" && name != ".ssh") || (root == "opt" && name != "disk-monitor"))
                && !name.is_empty()
                && !name.chars().any(char::is_control)
        }
        [Component::Normal(var), Component::Normal(area), Component::Normal(name)] => {
            let var = var.to_str().unwrap_or("");
            let area = area.to_str().unwrap_or("");
            let name = name.to_str().unwrap_or("");
            var == "var"
                && !name.is_empty()
                && !name.chars().any(char::is_control)
                && ((area == "lib" && !matches!(name, "docker" | "containerd" | "systemd" | "dpkg" | "apt" | "ucf"))
                    || (area == "log" && name != "journal"))
        }
        _ => false,
    };
    if !allowed {
        return Err("Ce dossier est hors des chemins nettoyables".into());
    }
    let full = Path::new(root).join(relative);
    let metadata = std::fs::symlink_metadata(&full).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("La cible n’est pas un dossier normal".into());
    }
    let root_canonical = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let parent_relative = relative
        .parent()
        .ok_or_else(|| "Dossier parent absent".to_owned())?;
    let parent_canonical = std::fs::canonicalize(root_canonical.join(parent_relative))
        .map_err(|e| e.to_string())?;
    if !parent_canonical.starts_with(&root_canonical) {
        return Err("Le chemin sort de la racine hôte".into());
    }
    let name = relative
        .file_name()
        .ok_or_else(|| "Nom de dossier absent".to_owned())?;
    let root_dir = Dir::open_ambient_dir(root, ambient_authority()).map_err(|e| e.to_string())?;
    let parent_dir = root_dir
        .open_dir(parent_relative)
        .map_err(|e| e.to_string())?;
    parent_dir
        .remove_dir_all(name)
        .map_err(|e| e.to_string())?;
    Ok("Dossier supprimé".to_owned())
}

// Capability-relative traversal: links cannot escape the two dedicated cache mounts.
// Only regular, single-link files with old access AND modification dates are eligible.
pub fn cache_files(root: &str, delete: bool) -> Result<Value> {
    use cap_std::{ambient_authority, fs::Dir};
    fn walk(
        dir: &Dir,
        cutoff: SystemTime,
        delete: bool,
        count: &mut u64,
        bytes: &mut u64,
        visited: &mut u64,
        start: std::time::Instant,
    ) -> Result<()> {
        for entry in dir.entries().map_err(|e| e.to_string())? {
            *visited += 1;
            if *visited > 200_000 || start.elapsed() > Duration::from_secs(30) {
                return Err("Limite de parcours atteinte; résultat potentiellement partiel".into());
            }
            let entry = entry.map_err(|e| e.to_string())?;
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                walk(
                    &dir.open_dir(entry.file_name()).map_err(|e| e.to_string())?,
                    cutoff,
                    delete,
                    count,
                    bytes,
                    visited,
                    start,
                )?;
            } else if kind.is_file() {
                let m = entry.metadata().map_err(|e| e.to_string())?;
                use cap_std::fs::MetadataExt;
                if m.nlink() != 1 {
                    continue;
                }
                if m.modified().map(|t| t.into_std() < cutoff).unwrap_or(false)
                    && m.accessed().map(|t| t.into_std() < cutoff).unwrap_or(false)
                {
                    if delete {
                        dir.remove_file(entry.file_name())
                            .map_err(|e| e.to_string())?;
                    }
                    *count += 1;
                    *bytes += m.blocks() * 512;
                }
            }
        }
        Ok(())
    }
    let canonical = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    if canonical != std::path::Path::new(root) {
        return Err("Racine de cache indirecte interdite".into());
    }
    let dir = Dir::open_ambient_dir(root, ambient_authority()).map_err(|e| e.to_string())?;
    let (mut count, mut bytes, mut visited) = (0, 0, 0);
    walk(
        &dir,
        SystemTime::now() - Duration::from_secs(7 * 86400),
        delete,
        &mut count,
        &mut bytes,
        &mut visited,
        std::time::Instant::now(),
    )?;
    Ok(json!({"files":count,"bytes":bytes}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn docker_image_references_use_inspected_image_ids() {
        let container_id = "a".repeat(64);
        let image_id = "b".repeat(64);
        let reference = parse_container_image_ref(&format!("{container_id}|sha256:{image_id}|/service-1|running")).unwrap();
        assert_eq!(reference.container_id, container_id);
        assert_eq!(reference.image_id, image_id);
        assert_eq!(reference.name, "service-1");
        assert_eq!(reference.status, "running");
        assert!(parse_container_image_ref("incomplete").is_err());
    }
    #[test]
    fn backup_deletion_is_limited_to_known_regular_files() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let dir = root.join("root/.omniroute/db_backups");
        std::fs::create_dir_all(&dir).unwrap();
        let target = "/root/.omniroute/db_backups/db_20260830_pre-migration.sqlite";
        let file = dir.join("db_20260830_pre-migration.sqlite");
        std::fs::write(&file, b"backup").unwrap();
        assert_eq!(inspect_backup(root.to_str().unwrap(), target).unwrap()["bytes"], 6);
        assert!(backup_location(root.to_str().unwrap(), "/var/backups/dpkg.status.0").is_ok());
        assert!(backup_location(root.to_str().unwrap(), "/var/backups/apt.extended_states.6.gz").is_ok());
        assert!(backup_location(root.to_str().unwrap(), "/var/backups/dpkg.status.0/secret").is_err());
        assert!(backup_location(root.to_str().unwrap(), "/var/backups/unrelated.bak").is_err());
        assert!(backup_location(root.to_str().unwrap(), "/data/disk_monitor.db").is_err());
        assert!(backup_location(root.to_str().unwrap(), "/root/.omniroute/db_backups/../secret").is_err());
        let link_target = "/root/.omniroute/db_backups/db_escape_pre-migration.sqlite";
        std::os::unix::fs::symlink("/etc/passwd", dir.join("db_escape_pre-migration.sqlite")).unwrap();
        assert!(inspect_backup(root.to_str().unwrap(), link_target).is_err());
        assert!(remove_backup(root.to_str().unwrap(), link_target).is_err());
        assert!(remove_backup(root.to_str().unwrap(), target).is_ok());
        assert!(!file.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn sizes() {
        assert_eq!(size("1.5GB (30%)"), 1_500_000_000);
        assert_eq!(size("2MiB"), 2_097_152);
        assert_eq!(size("oops"), 0);
    }
    #[test]
    fn disk_real() {
        let v = disk("/").unwrap();
        assert!(v["total"].as_u64().unwrap() > 0);
        assert!(v["free"].as_u64().unwrap() <= v["total"].as_u64().unwrap());
    }
    #[test]
    fn cache_protects_links_and_recent_files() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&root).unwrap();
        let file = root.join("recent");
        std::fs::write(&file, b"keep").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", root.join("escape")).unwrap();
        assert_eq!(
            cache_files(root.to_str().unwrap(), true).unwrap()["files"],
            0
        );
        assert!(file.exists());
        assert!(root.join("escape").symlink_metadata().is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cache_removes_only_old_single_link_files() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&root).unwrap();
        let old = root.join("old");
        let linked = root.join("linked");
        for path in [&old, &linked] {
            std::fs::write(path, b"cache content").unwrap();
            let time = SystemTime::now() - Duration::from_secs(10 * 86400);
            std::fs::File::open(path)
                .unwrap()
                .set_times(
                    std::fs::FileTimes::new()
                        .set_accessed(time)
                        .set_modified(time),
                )
                .unwrap();
        }
        std::fs::hard_link(&linked, root.join("hardlink")).unwrap();
        assert_eq!(
            cache_files(root.to_str().unwrap(), false).unwrap()["files"],
            1
        );
        assert!(old.exists());
        assert_eq!(
            cache_files(root.to_str().unwrap(), true).unwrap()["files"],
            1
        );
        assert!(!old.exists());
        assert!(linked.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn commands_report_failure_and_timeout() {
        assert!(run("false", &[], 5).await.is_err());
        assert!(run("sleep", &["10"], 1)
            .await
            .unwrap_err()
            .contains("délai dépassé"));
    }
}
