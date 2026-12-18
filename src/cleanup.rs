use crate::{
    system::{self, Result},
    App,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn catalog() -> Value {
    json!([
        {"action":"safe","title":"Nettoyage prudent complet","risk":"safe","description":"Caches de build inutilisés depuis 24 h, images dangling de plus de 7 jours, caches npm/pip anciens et journaux archivés au-delà de 200 Mo."},
        {"action":"docker_builder","title":"Caches de tous les builders Docker","risk":"safe","description":"Builders locaux seulement. Cache inutilisé depuis 24 h ; prochaines constructions plus lentes."},
        {"action":"docker_builder_prune_all","title":"Purger tout le cache de build Docker","risk":"danger","description":"Supprime tout le cache de build inutilisé du builder Docker par défaut, sans toucher aux images, conteneurs, volumes ni fichiers du projet. Les prochaines constructions peuvent être plus lentes."},
        {"action":"docker_images","title":"Images dangling anciennes","risk":"safe","description":"Images sans tag de plus de 7 jours. Docker protège celles utilisées par un conteneur."},
        {"action":"docker_system_prune","title":"Docker system prune","risk":"danger","description":"Supprime les conteneurs arrêtés, réseaux inutilisés, images dangling et caches de build. Ne supprime pas les volumes. Les conteneurs arrêtés perdent leur couche inscriptible."},
        {"action":"docker_system_prune_all","title":"Docker system prune --all","risk":"danger","description":"Comme system prune, et supprime aussi toutes les images non utilisées par un conteneur. Les volumes sont conservés ; les images devront être retéléchargées."},
        {"action":"npm","title":"Cache npm ancien","risk":"safe","description":"Fichiers non consultés et non modifiés depuis 7 jours."},
        {"action":"pip","title":"Cache pip ancien","risk":"safe","description":"Fichiers non consultés et non modifiés depuis 7 jours."},
        {"action":"logs","title":"Journaux archivés","risk":"caution","description":"Vacuum natif systemd, conserve 200 Mo. Les anciennes traces supprimées ne sont pas récupérables."},
        {"action":"docker_containers","title":"Conteneurs arrêtés sélectionnés","risk":"danger","description":"Sélection explicite d’identifiants. La couche inscriptible sera perdue. Les volumes sont conservés."},
        {"action":"docker_volumes","title":"Volumes détachés sélectionnés","risk":"danger","description":"Sélection explicite de noms : suppression définitive des données, même si un ancien projet les référence."},
        {"action":"backup_file","title":"Sauvegarde sélectionnée","risk":"danger","description":"Supprime définitivement une archive de sauvegarde identifiée et revérifiée. La restauration correspondante ne sera plus possible."}
    ])
}
pub fn safe(action: &str) -> bool {
    matches!(
        action,
        "safe" | "docker_builder" | "docker_images" | "npm" | "pip" | "logs" | "docker_prune"
    )
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Request {
    pub action: String,
    #[serde(default)]
    pub targets: Vec<String>,
    #[serde(default)]
    pub items: Vec<BatchItem>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct BatchItem {
    pub action: String,
    pub target: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Plan {
    pub id: String,
    pub action: String,
    pub targets: Vec<String>,
    pub expires: u64,
    pub confirmation: String,
    pub details: Value,
    #[serde(default)]
    pub items: Vec<BatchItem>,
}

pub async fn preview(app: &App, req: Request) -> Result<Plan> {
    let mut details = json!({"policy":"Les ressources sont revérifiées à l’exécution. Estimation ≠ gain garanti."});
    let mut targets = req.targets;
    let mut items = req.items;
    if req.action == "batch" {
        if !targets.is_empty() || items.is_empty() || items.len() > 100 {
            return Err("Sélectionnez entre 1 et 100 ressources".into());
        }
        items.sort_by(|a, b| (&a.action, &a.target).cmp(&(&b.action, &b.target)));
        items.dedup_by(|a, b| a.action == b.action && a.target == b.target);
        let mut resources = Vec::new();
        for item in &items {
            if !matches!(item.action.as_str(), "directory" | "docker_containers" | "docker_volumes" | "docker_builder" | "docker_image" | "backup_file") {
                return Err("Type de ressource interdit dans la sélection".into());
            }
            if !matches!(item.action.as_str(), "directory" | "backup_file") {
                validate_target(&item.target)?;
            }
            let snapshot = match item.action.as_str() {
                "directory" => inspect_directory(&app.root, &item.target).await?,
                "backup_file" => system::inspect_backup(&app.root, &item.target)?,
                "docker_builder" => {
                    if !system::builders().await?.contains(&item.target) {
                        return Err(format!("Builder absent : {}", item.target).into());
                    }
                    json!({"builder":item.target})
                }
                _ => inspect(&item.action, &item.target).await?,
            };
            resources.push(json!({"action":item.action,"target":item.target,"snapshot":snapshot}));
        }
        details["resources"] = json!(resources);
        details["policy"] = json!("Chaque ressource est revérifiée juste avant son traitement. Les suppressions peuvent réussir partiellement ; le résultat est affiché pour chaque élément.");
    } else if matches!(req.action.as_str(), "docker_system_prune" | "docker_system_prune_all" | "docker_builder_prune_all") {
        if !targets.is_empty() {
            return Err("Cette action ne prend pas de cibles".into());
        }
        details["policy"] = json!(match req.action.as_str() {
            "docker_system_prune_all" => "Purge Docker native avec --all : supprime aussi les images non utilisées par un conteneur ; conserve les volumes.",
            "docker_builder_prune_all" => "Supprime tout le cache de build inutilisé du builder Docker par défaut. Les images, conteneurs, volumes et fichiers du projet sont conservés.",
            _ => "Purge Docker native : supprime les conteneurs arrêtés, réseaux et images dangling, ainsi que les caches de build ; conserve les volumes.",
        });
    } else if req.action == "directory" {
        if targets.len() != 1 {
            return Err("Sélectionnez un seul dossier analysé".into());
        }
        details["resources"] = json!([inspect_directory(&app.root, &targets[0]).await?]);
    } else if req.action == "backup_file" {
        if targets.len() != 1 {
            return Err("Sélectionnez une seule sauvegarde analysée".into());
        }
        details["resources"] = json!([system::inspect_backup(&app.root, &targets[0])?]);
    } else if req.action == "docker_builder" && !targets.is_empty() {
        if targets.len() != 1 || validate_target(&targets[0]).is_err() {
            return Err("Un seul nom de builder local est autorisé".into());
        }
        let names = system::builders().await?;
        if !names.contains(&targets[0]) {
            return Err("Builder local absent ou non admissible".into());
        }
        details["builders"] = json!([targets[0]]);
    } else if !safe(&req.action) {
        if !matches!(req.action.as_str(), "docker_containers" | "docker_volumes" | "docker_image") {
            return Err("Action non prise en charge".into());
        }
        if targets.is_empty() || targets.len() > 100 {
            return Err("Sélectionnez entre 1 et 100 ressources".into());
        }
        targets.sort();
        targets.dedup();
        for target in &targets {
            validate_target(target)?;
        }
        let mut resources = Vec::new();
        for target in &targets {
            resources.push(inspect(&req.action, target).await?);
        }
        details["resources"] = json!(resources);
    } else {
        if !targets.is_empty() {
            return Err("Cette action ne prend pas de cibles".into());
        }
        if req.action == "npm" || req.action == "pip" {
            let path = format!("/cleanup/{}", req.action);
            details["estimate"] =
                tokio::task::spawn_blocking(move || system::cache_files(&path, false))
                    .await
                    .map_err(|e| e.to_string())??;
        }
        if req.action == "docker_builder" || req.action == "safe" || req.action == "docker_prune" {
            details["builders"] = json!(system::builders().await?);
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    let confirmation = if req.action == "directory" {
        format!("SUPPRIMER {}", targets.join(","))
    } else if req.action == "batch" {
        format!("EXÉCUTER {} ACTIONS", items.len())
    } else if req.action == "docker_system_prune_all" {
        "PURGER DOCKER ET IMAGES".to_owned()
    } else if req.action == "docker_system_prune" {
        "PURGER DOCKER".to_owned()
    } else if req.action == "docker_builder_prune_all" {
        "PURGER LE CACHE DE BUILD".to_owned()
    } else if safe(&req.action) {
        "NETTOYER".to_owned()
    } else {
        format!("SUPPRIMER {}", targets.join(","))
    };
    let plan = Plan {
        id,
        action: req.action,
        targets,
        expires: now() + 600,
        confirmation,
        details,
        items,
    };
    let conn = app.db()?;
    conn.execute("DELETE FROM cleanup_plans WHERE expires < ?1", [now()])
        .map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO cleanup_plans(id,payload,expires) VALUES(?1,?2,?3)",
        rusqlite::params![plan.id, serde_json::to_string(&plan).unwrap(), plan.expires],
    )
    .map_err(|e| e.to_string())?;
    Ok(plan)
}
pub fn validate_target(s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 128
        || s.starts_with('-')
        || !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
    {
        Err("Identifiant de ressource invalide".into())
    } else {
        Ok(())
    }
}
async fn inspect_directory(root: &str, target: &str) -> Result<Value> {
    validate_directory_target(target)?;
    let path = std::path::Path::new(root).join(target.trim_start_matches('/'));
    let metadata = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("La cible n’est pas un dossier normal".into());
    }
    let full = path.to_str().ok_or_else(|| "Chemin invalide".to_owned())?;
    let output = system::run("du", &["-x", "-B1", "--summarize", "--", full], 60).await?;
    let bytes = output
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(|| "Taille du dossier indisponible".to_owned())?;
    Ok(json!({"path":target,"bytes":bytes}))
}
fn validate_directory_target(target: &str) -> Result<()> {
    if !target.starts_with('/') || target.contains(char::from(92)) || target.contains(char::from(0)) {
        return Err("Chemin de dossier invalide".into());
    }
    let parts: Vec<&str> = target.split('/').filter(|part| !part.is_empty()).collect();
    let allowed = match parts.as_slice() {
        ["tmp", name] => !name.is_empty() && *name != "." && *name != ".." && !name.chars().any(char::is_control),
        ["root", name] => !matches!(*name, "." | ".." | ".ssh") && !name.is_empty() && !name.chars().any(char::is_control),
        ["opt", name] => !matches!(*name, "." | ".." | "disk-monitor") && !name.is_empty() && !name.chars().any(char::is_control),
        ["var", "lib", name] => !matches!(*name, "." | ".." | "docker" | "containerd" | "systemd" | "dpkg" | "apt" | "ucf") && !name.is_empty() && !name.chars().any(char::is_control),
        ["var", "log", name] => !matches!(*name, "." | ".." | "journal") && !name.is_empty() && !name.chars().any(char::is_control),
        _ => false,
    };
    if allowed {
        Ok(())
    } else {
        Err("Ce dossier est hors des chemins nettoyables ou géré par le système".into())
    }
}
async fn inspect(action: &str, target: &str) -> Result<Value> {
    if action == "docker_containers" {
        if target.len() != 64 || !target.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("Identifiant complet du conteneur requis".into());
        }
        let out = system::run(
            "docker",
            &[
                "inspect",
                "--type",
                "container",
                "--format",
                "{{json .}}",
                target,
            ],
            30,
        )
        .await?;
        let v: Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
        let status = v["State"]["Status"].as_str().unwrap_or("");
        if !matches!(status, "exited" | "created" | "dead") {
            return Err(format!("Conteneur actif ou état non admissible : {target}"));
        }
        Ok(json!({"id":target,"name":v["Name"],"state":status,"mounts":v["Mounts"]}))
    } else if action == "docker_image" {
        if target.len() != 64 || !target.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("Identifiant complet de l’image requis".into());
        }
        let out = system::run("docker", &["image", "ls", "--filter", "dangling=true", "--no-trunc", "--format", "json"], 30).await?;
        let rows = system::lines_json(&out)?;
        let image = rows.iter().find(|row| row["ID"].as_str().is_some_and(|id| id.ends_with(target) || id.trim_start_matches("sha256:") == target)).ok_or_else(|| "Image absente ou non admissible : elle n’est plus dangling".to_owned())?;
        let references = system::container_image_references().await?;
        let users: Vec<_> = references.iter().filter(|reference| reference.image_id == target).collect();
        if !users.is_empty() {
            let names = users.iter().map(|reference| format!("{} ({})", reference.name, reference.status)).collect::<Vec<_>>().join(", ");
            return Err(format!("Image utilisée par un conteneur : {names}. Supprimez d’abord ce conteneur si son projet n’en a plus besoin."));
        }
        Ok(json!({"id":target,"repository":image["Repository"],"tag":image["Tag"],"size":image["Size"],"dangling":true}))
    } else {
        let out = system::run(
            "docker",
            &["volume", "ls", "-q", "--filter", "dangling=true"],
            30,
        )
        .await?;
        if !out.lines().any(|s| s == target) {
            return Err(format!("Volume absent ou utilisé : {target}"));
        }
        let out = system::run("docker", &["volume", "inspect", target], 30).await?;
        let v: Vec<Value> = serde_json::from_str(&out).map_err(|e| e.to_string())?;
        if v[0]["Driver"] != "local" || v[0]["Options"].as_object().is_some_and(|o| !o.is_empty()) {
            return Err("Volume externe ou avec options : exclu du nettoyage".into());
        }
        Ok(
            json!({"name":target,"labels":v[0]["Labels"],"created":v[0]["CreatedAt"],"warning":"Données persistantes, suppression irréversible"}),
        )
    }
}

pub async fn execute(app: &App, plan: Plan, actor: &str) -> Result<Value> {
    let _guard = app
        .cleanup
        .try_lock()
        .map_err(|_| "Un nettoyage est déjà en cours".to_string())?;
    let before = system::disk(&app.root)?;
    let history_id = {
        let mut db = app.db()?;
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let count = tx
            .execute(
                "DELETE FROM cleanup_plans WHERE id=?1 AND expires>=?2",
                rusqlite::params![plan.id, now()],
            )
            .map_err(|e| e.to_string())?;
        if count != 1 {
            return Err("Aperçu expiré ou déjà exécuté".into());
        }
        tx.execute("INSERT INTO cleanup_history(action,status,details,created_at) VALUES(?1,'running',?2,?3)",rusqlite::params![plan.action,format!("acteur={actor}; cibles={:?}",plan.targets),chrono::Utc::now().to_rfc3339()]).map_err(|e|e.to_string())?;
        let id = tx.last_insert_rowid();
        tx.commit().map_err(|e| e.to_string())?;
        id
    };
    let mut steps = Vec::new();
    if plan.action == "batch" {
        for item in &plan.items {
            let saved = plan.details["resources"].as_array().and_then(|rows| rows.iter().find(|row| row["action"] == item.action && row["target"] == item.target));
            let current = match item.action.as_str() {
                "directory" => inspect_directory(&app.root, &item.target).await,
                "backup_file" => system::inspect_backup(&app.root, &item.target),
                "docker_builder" => system::builders().await.and_then(|names| if names.contains(&item.target) { Ok(json!({"builder":item.target})) } else { Err("Builder absent depuis l’aperçu".into()) }),
                _ => inspect(&item.action, &item.target).await,
            };
            let result = match (saved, current) {
                (Some(saved), Ok(current)) if saved["snapshot"] == current => match item.action.as_str() {
                    "docker_containers" => system::run("docker", &["container", "rm", &item.target], 60).await,
                    "docker_volumes" => system::run("docker", &["volume", "rm", &item.target], 60).await,
                    "docker_image" => system::run("docker", &["image", "rm", &item.target], 60).await,
                    "docker_builder" => system::run("docker", &["buildx", "prune", "--builder", &item.target, "--all", "--force", "--filter", "until=24h"], 300).await,
                    "directory" => system::remove_scanned_directory(&app.root, &item.target),
                    "backup_file" => system::remove_backup(&app.root, &item.target),
                    _ => Err("Action interdite".into()),
                },
                (_, Err(error)) => Err(error),
                _ => Err("Ressource modifiée depuis l’aperçu : aucun changement effectué".into()),
            };
            steps.push(step(&format!("{}:{}", item.action, item.target), result));
        }
    } else if matches!(plan.action.as_str(), "docker_containers" | "docker_volumes" | "docker_image" | "directory" | "backup_file") {
        for target in &plan.targets {
            let current = if plan.action == "directory" {
                inspect_directory(&app.root, target).await
            } else if plan.action == "backup_file" {
                system::inspect_backup(&app.root, target)
            } else {
                inspect(&plan.action, target).await
            };
            let result = match current {
                Ok(current) => {
                    if !plan.details["resources"]
                        .as_array()
                        .is_some_and(|rows| rows.contains(&current))
                    {
                        steps.push(step(
                            target,
                            Err("Ressource modifiée depuis l’aperçu : refaire l’analyse".into()),
                        ));
                        continue;
                    }
                    if plan.action == "docker_containers" {
                        system::run("docker", &["container", "rm", target], 60).await
                    } else if plan.action == "docker_volumes" {
                        system::run("docker", &["volume", "rm", target], 60).await
                    } else if plan.action == "docker_image" {
                        system::run("docker", &["image", "rm", target], 60).await
                    } else if plan.action == "backup_file" {
                        system::remove_backup(&app.root, target)
                    } else {
                        system::remove_scanned_directory(&app.root, target)
                    }
                }
                Err(e) => Err(e),
            };
            steps.push(step(target, result));
        }
    } else {
        let actions: Vec<&str> = if plan.action == "safe" || plan.action == "docker_prune" {
            vec!["docker_builder", "docker_images", "npm", "pip", "logs"]
        } else {
            vec![&plan.action]
        };
        for action in actions {
            if action == "docker_builder" {
                match system::builders().await {
                    Ok(names) => {
                        if !plan.targets.is_empty() && !plan.targets.iter().all(|target| names.contains(target)) {
                            steps.push(step(action, Err("Builder modifié depuis l’analyse : relancez l’analyse".into())));
                            continue;
                        }
                        let selected = if plan.targets.is_empty() { names } else { plan.targets.clone() };
                        for name in selected {
                            // Only local engines are in this deployment's Docker context.
                            steps.push(step(
                                &format!("builder:{name}"),
                                system::run(
                                    "docker",
                                    &[
                                        "buildx",
                                        "prune",
                                        "--builder",
                                        &name,
                                        "--all",
                                        "--force",
                                        "--filter",
                                        "until=24h",
                                    ],
                                    300,
                                )
                                .await,
                            ));
                        }
                    }
                    Err(e) => steps.push(step(action, Err(e))),
                }
            } else {
                let result = match action {
                    "docker_images" => {
                        system::run(
                            "docker",
                            &["image", "prune", "--force", "--filter", "until=168h"],
                            120,
                        )
                        .await
                    }
                    "docker_system_prune" => {
                        system::run("docker", &["system", "prune", "--force"], 300).await
                    }
                    "docker_system_prune_all" => {
                        system::run("docker", &["system", "prune", "--all", "--force"], 300).await
                    }
                    "docker_builder_prune_all" => {
                        system::run("docker", &["builder", "prune", "--all", "--force"], 300).await
                    }
                    "logs" => {
                        system::run(
                            "journalctl",
                            &["--directory=/cleanup/journal", "--vacuum-size=200M"],
                            60,
                        )
                        .await
                    }
                    "npm" | "pip" => {
                        let path = format!("/cleanup/{action}");
                        tokio::task::spawn_blocking(move || system::cache_files(&path, true))
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r)
                            .map(|v| v.to_string())
                    }
                    _ => Err("Action interdite".into()),
                };
                steps.push(step(action, result));
            }
        }
    }
    let after = system::disk(&app.root);
    let after_free = after
        .as_ref()
        .ok()
        .and_then(|v| v["free"].as_u64())
        .unwrap_or(0);
    let freed = after_free.saturating_sub(before["free"].as_u64().unwrap_or(0));
    let reported_freed = reported_reclaimed(&steps);
    let ok = after.is_ok() && steps.iter().all(|v| v["ok"] == true);
    let details = json!({"actor":actor,"steps":steps,"measurement":"Hausse nette de l’espace disponible mesurée avant/après. Les commandes peuvent aussi rapporter de l’espace récupéré ; les écritures concurrentes peuvent masquer une hausse nette.","reported_freed_bytes":reported_freed,"after":after.ok()});
    app.db()?
        .execute(
            "UPDATE cleanup_history SET status=?1,space_freed_bytes=?2,details=?3 WHERE id=?4",
            rusqlite::params![
                if ok { "ok" } else { "partial" },
                freed,
                details.to_string(),
                history_id
            ],
        )
        .map_err(|e| e.to_string())?;
    // Keep long-running automatic/manual operation from growing the SQLite
    // history without bound. The newest 500 records remain available.
    app.db()?
        .execute(
            "DELETE FROM cleanup_history WHERE id NOT IN (SELECT id FROM cleanup_history ORDER BY id DESC LIMIT 500)",
            [],
        )
        .map_err(|e| e.to_string())?;
    Ok(json!({"ok":ok,"action":plan.action,"freed":freed,"reported_freed":reported_freed,"details":details}))
}
fn reported_reclaimed(steps: &[Value]) -> u64 {
    steps
        .iter()
        .filter_map(|step| step["output"].as_str())
        .map(|output| {
            if let Ok(value) = serde_json::from_str::<Value>(output) {
                if let Some(bytes) = value["bytes"].as_u64() {
                    return bytes;
                }
            }
            output
                .lines()
                .filter_map(|line| {
                    let lower = line.to_ascii_lowercase();
                    if lower.contains("reclaimed") || lower.contains("total:") {
                        line.split_whitespace().last()
                    } else {
                        lower
                            .find("freed")
                            .and_then(|i| line.get(i + "freed".len()..))
                            .and_then(|tail| tail.split_whitespace().next())
                    }
                })
                .map(system::size)
                .sum()
        })
        .sum()
}
fn step(name: &str, result: Result<String>) -> Value {
    match result {
        Ok(out) => json!({"step":name,"ok":true,"output":out}),
        Err(e) => json!({"step":name,"ok":false,"error":e}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn target_injection() {
        for s in ["-f", "../../root", "a;b", "", "a\nb"] {
            assert!(validate_target(s).is_err());
        }
        assert!(validate_target("my-volume_1").is_ok());
    }
    #[test]
    fn automation_policy() {
        assert!(!safe("docker_volumes"));
        assert!(!safe("docker_containers"));
        assert!(!safe("nvm"));
        assert!(safe("safe"));
    }
}
