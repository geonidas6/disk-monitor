mod cleanup;
mod system;
use axum::{
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};
use subtle::ConstantTimeEq;
use system::Result as AppResult;

struct App {
    path: PathBuf,
    root: String,
    secret: String,
    internal: String,
    cleanup: tokio::sync::Mutex<()>,
    scan: tokio::sync::Mutex<()>,
    login: tokio::sync::Mutex<(u64, u32)>,
    client: reqwest::Client,
}
impl App {
    fn db(&self) -> AppResult<rusqlite::Connection> {
        let c = rusqlite::Connection::open(&self.path).map_err(|e| e.to_string())?;
        c.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        Ok(c)
    }
    fn setting(&self, key: &str) -> AppResult<Option<String>> {
        self.db()?
            .query_row("SELECT value FROM app_settings WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| e.to_string())
    }
    fn save(&self, key: &str, value: &str) -> AppResult<()> {
        self.db()?.execute("INSERT INTO app_settings(key,value,updated_at) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",rusqlite::params![key,value,chrono::Utc::now().to_rfc3339()]).map_err(|e|e.to_string())?;
        Ok(())
    }
}
struct ApiError(StatusCode, String);
impl From<String> for ApiError {
    fn from(e: String) -> Self {
        Self(StatusCode::BAD_REQUEST, e)
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"detail":self.1}))).into_response()
    }
}
type Api<T> = std::result::Result<Json<T>, ApiError>;
#[derive(Serialize, Deserialize)]
struct Claims {
    sub: String,
    email: String,
    role: String,
    exp: u64,
}
fn authorize(app: &App, h: &HeaderMap) -> std::result::Result<Claims, ApiError> {
    let token = h
        .get("authorization")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or_else(|| ApiError(StatusCode::UNAUTHORIZED, "Connexion requise".into()))?;
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256);
    validation.leeway = 0;
    let claims = jsonwebtoken::decode::<Claims>(
        token,
        &jsonwebtoken::DecodingKey::from_secret(app.secret.as_bytes()),
        &validation,
    )
    .map_err(|_| {
        ApiError(
            StatusCode::UNAUTHORIZED,
            "Session invalide ou expirée".into(),
        )
    })?
    .claims;
    let current = app
        .db()?
        .query_row(
            "SELECT email,role FROM users WHERE id=?1",
            [&claims.sub],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if current != Some((claims.email.clone(), "admin".into())) || claims.role != "admin" {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Accès administrateur requis".into(),
        ));
    }
    Ok(claims)
}

#[derive(Deserialize)]
struct Login {
    email: String,
    password: String,
}
async fn login(State(app): State<Arc<App>>, Json(input): Json<Login>) -> Api<Value> {
    if input.email.len() > 254 || input.password.len() > 256 {
        return Err("Entrée trop longue".to_owned().into());
    }
    {
        let mut guard = app.login.lock().await;
        if cleanup::now() - guard.0 > 60 {
            *guard = (cleanup::now(), 0);
        }
        guard.1 += 1;
        if guard.1 > 20 {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Trop de tentatives, réessayez dans une minute".into(),
            ));
        }
    }
    let row = app
        .db()?
        .query_row(
            "SELECT id,password_hash,role FROM users WHERE email=?1",
            [&input.email],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;
    // Dummy bcrypt also avoids a fast missing-user path.
    let hash = row
        .as_ref()
        .map(|r| r.1.clone())
        .unwrap_or_else(|| "$2b$12$KIXxU7bM3bDttd0x0JZvOeG1h3aYQQl7Me7BSpJ.QUDcXZ3GFWx3y".into());
    let valid =
        tokio::task::spawn_blocking(move || bcrypt::verify(input.password, &hash).unwrap_or(false))
            .await
            .map_err(|e| e.to_string())?;
    let row = row
        .filter(|_| valid)
        .ok_or_else(|| ApiError(StatusCode::UNAUTHORIZED, "Identifiants incorrects".into()))?;
    let claims = Claims {
        sub: row.0,
        email: input.email,
        role: row.2,
        exp: cleanup::now() + 8 * 3600,
    };
    let token = jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(app.secret.as_bytes()),
    )
    .map_err(|e| e.to_string())?;
    app.db()?
        .execute(
            "UPDATE users SET last_login=?1 WHERE id=?2",
            rusqlite::params![chrono::Utc::now().to_rfc3339(), claims.sub],
        )
        .map_err(|e| e.to_string())?;
    Ok(Json(json!({"token":token,"user":claims})))
}
async fn me(State(app): State<Arc<App>>, h: HeaderMap) -> Api<Value> {
    Ok(Json(serde_json::to_value(authorize(&app, &h)?).unwrap()))
}
async fn stats(State(app): State<Arc<App>>, h: HeaderMap) -> Api<Value> {
    authorize(&app, &h)?;
    Ok(Json(system::stats(&app.root).await?))
}
async fn analysis(State(app): State<Arc<App>>, h: HeaderMap) -> Api<Value> {
    authorize(&app, &h)?;
    let _guard = app
        .scan
        .try_lock()
        .map_err(|_| ApiError(StatusCode::CONFLICT, "Une analyse est déjà en cours".into()))?;
    let mut v = system::analysis(&app.root).await;
    v["actions"] = cleanup::catalog();
    Ok(Json(v))
}
async fn catalog(State(app): State<Arc<App>>, h: HeaderMap) -> Api<Value> {
    authorize(&app, &h)?;
    Ok(Json(cleanup::catalog()))
}
async fn preview(
    State(app): State<Arc<App>>,
    h: HeaderMap,
    Json(req): Json<cleanup::Request>,
) -> Api<cleanup::Plan> {
    authorize(&app, &h)?;
    Ok(Json(cleanup::preview(&app, req).await?))
}
#[derive(Deserialize)]
struct Execution {
    plan_id: String,
    confirmation: String,
}
async fn execute(
    State(app): State<Arc<App>>,
    h: HeaderMap,
    Json(req): Json<Execution>,
) -> Api<Value> {
    let actor = authorize(&app, &h)?;
    let payload: String = app
        .db()?
        .query_row(
            "SELECT payload FROM cleanup_plans WHERE id=?1",
            [req.plan_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Aperçu absent ou déjà utilisé".to_owned())?;
    let plan: cleanup::Plan = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
    if req.confirmation != plan.confirmation {
        return Err("Confirmation incorrecte".to_owned().into());
    }
    Ok(Json(cleanup::execute(&app, plan, &actor.email).await?))
}
async fn cron(
    State(app): State<Arc<App>>,
    h: HeaderMap,
    Json(req): Json<cleanup::Request>,
) -> Api<Value> {
    let given = h
        .get("x-internal-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if given.is_empty() || !bool::from(given.as_bytes().ct_eq(app.internal.as_bytes())) {
        return Err(ApiError(StatusCode::UNAUTHORIZED, "Token invalide".into()));
    }
    if !cleanup::safe(&req.action) || !req.targets.is_empty() {
        return Err(
            "Action automatique interdite ; aperçu et sélection manuels requis"
                .to_owned()
                .into(),
        );
    }
    let plan = cleanup::preview(&app, req).await?;
    Ok(Json(cleanup::execute(&app, plan, "cronicle").await?))
}
#[derive(Deserialize)]
struct Limit {
    limit: Option<u32>,
}
async fn history(State(app): State<Arc<App>>, h: HeaderMap, Query(q): Query<Limit>) -> Api<Value> {
    authorize(&app, &h)?;
    let db = app.db()?;
    let mut stmt=db.prepare("SELECT id,action,status,space_freed_bytes,details,created_at FROM cleanup_history ORDER BY id DESC LIMIT ?1").map_err(|e|e.to_string())?;
    let rows=stmt.query_map([q.limit.unwrap_or(50).clamp(1,200)],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"action":r.get::<_,String>(1)?,"status":r.get::<_,String>(2)?,"space_freed_bytes":r.get::<_,i64>(3)?,"details":r.get::<_,Option<String>>(4)?,"created_at":r.get::<_,String>(5)?}))).map_err(|e|e.to_string())?.collect::<std::result::Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    Ok(Json(json!(rows)))
}
#[derive(Serialize, Deserialize, Clone)]
struct Policy {
    enabled: bool,
    threshold: u8,
    interval_minutes: u64,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold: 80,
            interval_minutes: 360,
        }
    }
}
fn policy(app: &App) -> AppResult<Policy> {
    Ok(app
        .setting("rust_policy")?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}
async fn get_policy(State(app): State<Arc<App>>, h: HeaderMap) -> Api<Policy> {
    authorize(&app, &h)?;
    Ok(Json(policy(&app)?))
}
async fn set_policy(
    State(app): State<Arc<App>>,
    h: HeaderMap,
    Json(p): Json<Policy>,
) -> Api<Policy> {
    authorize(&app, &h)?;
    if !(50..=98).contains(&p.threshold) || !(60..=10080).contains(&p.interval_minutes) {
        return Err("Seuil : 50–98 %, intervalle : 60–10080 minutes"
            .to_owned()
            .into());
    }
    app.save("rust_policy", &serde_json::to_string(&p).unwrap())?;
    Ok(Json(p))
}

fn cron_config(app: &App) -> AppResult<(String, String)> {
    Ok(app
        .db()?
        .query_row(
            "SELECT url,api_key FROM cronicle_config WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .unwrap_or_default())
}
async fn get_cron(State(app): State<Arc<App>>, h: HeaderMap) -> Api<Value> {
    authorize(&app, &h)?;
    let (url, key) = cron_config(&app)?;
    Ok(Json(json!({"url":url,"api_key_set":!key.is_empty()})))
}
#[derive(Deserialize)]
struct CronConfig {
    url: String,
    api_key: String,
}
async fn save_cron(
    State(app): State<Arc<App>>,
    h: HeaderMap,
    Json(c): Json<CronConfig>,
) -> Api<Value> {
    authorize(&app, &h)?;
    let url = c.url.trim_end_matches('/');
    let parsed = reqwest::Url::parse(url).map_err(|_| "URL invalide".to_owned())?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err("URL HTTP(S) requise".to_owned().into());
    }
    let key = if c.api_key.is_empty() {
        cron_config(&app)?.1
    } else {
        c.api_key
    };
    if key.is_empty() {
        return Err("Clé requise".to_owned().into());
    }
    app.db()?.execute("INSERT INTO cronicle_config(id,url,api_key,updated_at) VALUES(1,?1,?2,?3) ON CONFLICT(id) DO UPDATE SET url=excluded.url,api_key=excluded.api_key,updated_at=excluded.updated_at",rusqlite::params![url,key,chrono::Utc::now().to_rfc3339()]).map_err(|e|e.to_string())?;
    Ok(Json(json!({"ok":true})))
}
async fn cron_api(
    app: &App,
    url: &str,
    key: &str,
    method: &str,
    payload: Value,
) -> AppResult<Value> {
    let response = app
        .client
        .post(format!("{url}/api/app/{method}"))
        .header("X-API-Key", key)
        .json(&payload)
        .send()
        .await
        .map_err(|_| "Connexion Cronicle impossible".to_owned())?;
    if !response.status().is_success() {
        return Err(format!("Cronicle HTTP {}", response.status()));
    }
    let data: Value = response
        .json()
        .await
        .map_err(|_| "Réponse Cronicle invalide".to_owned())?;
    if data["code"].as_i64() != Some(0) {
        return Err(format!("Cronicle : {}", data["description"]));
    }
    Ok(data)
}
async fn redeploy(State(app): State<Arc<App>>, h: HeaderMap) -> Api<Value> {
    authorize(&app, &h)?;
    let (url, key) = cron_config(&app)?;
    if key.is_empty() {
        return Err("Cronicle non configuré".to_owned().into());
    }
    let url = url.trim_end_matches('/').trim_end_matches("/api");
    let schedule = cron_api(
        &app,
        url,
        &key,
        "get_schedule",
        json!({"offset":0,"limit":1000}),
    )
    .await?;
    let rows = schedule["rows"]
        .as_array()
        .ok_or_else(|| "Programme Cronicle invalide".to_owned())?;
    if schedule["list"]["length"]
        .as_u64()
        .unwrap_or(rows.len() as u64)
        > rows.len() as u64
    {
        return Err("Plus de 1000 événements : synchronisation refusée"
            .to_owned()
            .into());
    }
    let mut results = Vec::new();
    for (title, action, hour) in [
        ("Nettoyage Docker complet", "docker_prune", 3),
        ("Rotation des logs", "logs", 2),
        ("Nettoyage /tmp", "safe", 4),
        ("Nettoyage cache pnpm", "npm", 5),
    ] {
        let title = format!("Disk-Monitor - {title}");
        // Encode JSON and token as shell single-quoted literals, never interpolate raw credentials.
        let quoted = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
        let script=format!("#!/bin/sh\nset -eu\ncurl --fail-with-body --silent --show-error --max-time 1800 -X POST https://stat.it-sefako.com/disks/cleanup/execute/cron -H 'Content-Type: application/json' -H {} --data {}",quoted(&format!("X-Internal-Token: {}",app.internal)),quoted(&json!({"action":action}).to_string()));
        let mut payload = json!({"title":title,"enabled":1,"timezone":"Africa/Lome","category":"general","target":"allgrp","plugin":"shellplug","params":{"script":script},"timing":{"hours":[hour],"minutes":[0]},"max_children":1,"timeout":1800,"retries":0,"catch_up":0,"notes":"Rust v2 : caches seulement ; volumes et conteneurs exclus des tâches automatiques."});
        let existing = rows.iter().find(|v| v["title"] == title);
        let method = if let Some(v) = existing {
            payload["id"] = v["id"].clone();
            "update_event"
        } else {
            "create_event"
        };
        match cron_api(&app, url, &key, method, payload).await {
            Ok(_) => results.push(json!({"title":title,"ok":true})),
            Err(e) => results.push(json!({"title":title,"ok":false,"error":e})),
        }
    }
    Ok(Json(json!({"results":results})))
}

async fn scheduler(app: Arc<App>) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let result: AppResult<()> = async {
            let p = policy(&app)?;
            if !p.enabled {
                return Ok(());
            }
            let last = app
                .setting("rust_last_auto")?
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            if cleanup::now().saturating_sub(last) < p.interval_minutes * 60 {
                return Ok(());
            }
            let usage = system::disk(&app.root)?["use_percent"]
                .as_f64()
                .unwrap_or(0.0);
            if usage < p.threshold as f64 {
                return Ok(());
            }
            app.save("rust_last_auto", &cleanup::now().to_string())?;
            let plan = cleanup::preview(
                &app,
                cleanup::Request {
                    action: "safe".into(),
                    targets: vec![],
                    items: vec![],
                },
            )
            .await?;
            let result = cleanup::execute(&app, plan, "scheduler").await?;
            eprintln!("automatic_cleanup ok={}", result["ok"]);
            Ok(())
        }
        .await;
        if let Err(e) = result {
            eprintln!("scheduler: {e}");
        }
    }
}

fn initialize(path: &std::path::Path) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let db = rusqlite::Connection::open(path).map_err(|e| e.to_string())?;
    db.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| e.to_string())?;
    if db
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='users'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|e| e.to_string())?
        > 0
    {
        let backup = path.with_extension("pre-rust-v2.db");
        if !backup.exists() {
            db.backup(rusqlite::DatabaseName::Main, &backup, None)
                .map_err(|e| e.to_string())?;
        }
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS users(id TEXT PRIMARY KEY,email TEXT UNIQUE NOT NULL,password_hash TEXT NOT NULL,role TEXT NOT NULL DEFAULT 'admin',created_at TEXT NOT NULL,last_login TEXT);
        CREATE TABLE IF NOT EXISTS app_settings(key TEXT PRIMARY KEY,value TEXT NOT NULL,updated_at TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS cronicle_config(id INTEGER PRIMARY KEY CHECK(id=1),url TEXT NOT NULL,api_key TEXT NOT NULL,updated_at TEXT);
        CREATE TABLE IF NOT EXISTS cleanup_history(id INTEGER PRIMARY KEY AUTOINCREMENT,action TEXT NOT NULL,status TEXT NOT NULL,space_freed_bytes INTEGER DEFAULT 0,details TEXT,created_at TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS cleanup_plans(id TEXT PRIMARY KEY,payload TEXT NOT NULL,expires INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_cleanup_history_created ON cleanup_history(created_at);
        UPDATE cleanup_history SET status='interrupted' WHERE status='running';").map_err(|e|e.to_string())?;
    let count: i64 = db
        .query_row("SELECT count(*) FROM users", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if count == 0 {
        let email = std::env::var("ADMIN_EMAIL")
            .map_err(|_| "ADMIN_EMAIL requis pour une nouvelle installation".to_owned())?;
        let password = std::env::var("ADMIN_PASSWORD")
            .map_err(|_| "ADMIN_PASSWORD requis pour une nouvelle installation".to_owned())?;
        if password.len() < 12 {
            return Err("Mot de passe initial : 12 caractères minimum".into());
        }
        db.execute(
            "INSERT INTO users(id,email,password_hash,role,created_at) VALUES(?1,?2,?3,'admin',?4)",
            rusqlite::params![
                uuid::Uuid::new_v4().to_string(),
                email,
                bcrypt::hash(password, 12).map_err(|e| e.to_string())?,
                chrono::Utc::now().to_rfc3339()
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tokio::main]
async fn main() -> AppResult<()> {
    let path =
        PathBuf::from(std::env::var("DB_PATH").unwrap_or_else(|_| "/data/disk_monitor.db".into()));
    initialize(&path)?;
    let root = std::env::var("HOST_ROOT").unwrap_or_else(|_| "/host".into());
    system::disk(&root)?;
    let mut app = App {
        path,
        root,
        secret: String::new(),
        internal: String::new(),
        cleanup: tokio::sync::Mutex::new(()),
        scan: tokio::sync::Mutex::new(()),
        login: tokio::sync::Mutex::new((0, 0)),
        client: reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?,
    };
    for (key, env) in [
        ("rust_jwt_secret", "JWT_SECRET"),
        ("internal_token", "INTERNAL_TOKEN"),
    ] {
        let configured = std::env::var(env).ok().filter(|s| s.len() >= 32);
        let secret = configured
            .or(app.setting(key)?)
            .unwrap_or_else(|| format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4()));
        app.save(key, &secret)?;
        if key == "rust_jwt_secret" {
            app.secret = secret;
        } else {
            app.internal = secret;
        }
    }
    let app = Arc::new(app);
    tokio::spawn(scheduler(app.clone()));
    let routes=Router::new().route("/",get(index)).route("/login",get(index)).route("/admin",get(index)).route("/admin/settings",get(index))
        .route("/assets/app.css",get(styles)).route("/assets/app.js",get(script))
        .route("/health",get(||async{Json(json!({"status":"ok","service":"disk-monitor","version":env!("CARGO_PKG_VERSION"),"runtime":"rust"}))}))
        .route("/auth/login",post(login)).route("/auth/me",get(me))
        .route("/disks/stats",get(stats)).route("/disks/analysis",get(analysis)).route("/disks/actions",get(catalog))
        .route("/disks/cleanup/preview",post(preview)).route("/disks/cleanup/execute",post(execute)).route("/disks/cleanup/execute/cron",post(cron))
        .route("/disks/history",get(history)).route("/admin/cleanup/history",get(history))
        .route("/admin/policy",get(get_policy).post(set_policy))
        .route("/admin/cronicle/config",get(get_cron)).route("/admin/cronicle/save",post(save_cron)).route("/admin/cronicle/import",post(save_cron)).route("/admin/cronicle/redeploy",post(redeploy))
        .layer(DefaultBodyLimit::max(16384)).with_state(app);
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8000")
        .await
        .map_err(|e| e.to_string())?;
    eprintln!(
        "disk-monitor {} listening on :8000",
        env!("CARGO_PKG_VERSION")
    );
    axum::serve(listener, routes)
        .with_graceful_shutdown(async {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("SIGTERM handler");
            tokio::select! {_ = tokio::signal::ctrl_c()=>{},_ = term.recv()=>{}}
        })
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}
async fn index() -> Html<&'static str> {
    Html(include_str!("../static/index.html"))
}

async fn styles() -> impl IntoResponse {
    ([(axum::http::header::CONTENT_TYPE,"text/css; charset=utf-8"),(axum::http::header::CACHE_CONTROL,"no-cache")],include_str!("../static/app.css"))
}

async fn script() -> impl IntoResponse {
    ([(axum::http::header::CONTENT_TYPE,"text/javascript; charset=utf-8"),(axum::http::header::CACHE_CONTROL,"no-cache")],include_str!("../static/app.js"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migration_preserves_users_and_creates_consistent_backup() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("monitor.db");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE users(id TEXT PRIMARY KEY,email TEXT UNIQUE NOT NULL,password_hash TEXT NOT NULL,role TEXT NOT NULL,created_at TEXT NOT NULL,last_login TEXT);INSERT INTO users VALUES('existing','existing@example.com','existing-hash','admin','date',NULL);").unwrap();
        drop(db);
        initialize(&path).unwrap();
        initialize(&path).unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT password_hash FROM users WHERE id='existing'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "existing-hash"
        );
        let backup = rusqlite::Connection::open(path.with_extension("pre-rust-v2.db")).unwrap();
        assert_eq!(
            backup
                .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        drop(backup);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
