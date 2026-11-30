# Disk Monitor 2 — Rust

Service de surveillance du VPS, interface française sur `https://stat.it-sefako.com`. Backend Rust/Axum, interface statique embarquée dans le binaire, SQLite existant conservé. Aucun runtime Python ou JavaScript requis côté serveur.

## Interface mobile

Interface claire, navigation inférieure sur téléphone et barre latérale sur ordinateur. Les vues Vue d’ensemble, Nettoyage, Analyse, Activité et Paramètres sont accessibles sans rechargement. Les champs de connexion sont adaptés au clavier mobile ; le mot de passe peut être affiché. Le stockage, les ressources Docker et les résultats sont présentés en cartes. Les informations techniques restent disponibles dans des détails dépliables.

Les suppressions conservent leur aperçu serveur à usage unique. La fenêtre affiche les cibles et l’expiration du plan ; le bouton d’exécution reste désactivé tant que le texte exact n’est pas saisi. Aucun nettoyage n’est déclenché à l’ouverture d’un onglet ou à la connexion. CSS et JavaScript sont servis par Rust sous `/assets/`, sans dépendance externe, et embarqués dans le binaire : reconstruire l’image après toute modification de `static/`.

Tests de navigateur : `NODE_PATH=/chemin/vers/node_modules node tests/ui.cjs`, avec Playwright et Chromium installés. Ils utilisent des réponses API simulées (aucune suppression réelle) et vérifient les écrans 320, 390, 768 et 1440 pixels : connexion, erreurs, navigation, absence de débordement horizontal, sélection de ressources, confirmations, plans expirés, activité et déconnexion. Captures dans `/tmp/disk-monitor-ui` (configurable avec UI_ARTIFACTS).

## Installation

`docker compose up -d --build` depuis ce répertoire. Le build exécute les tests et utilise Cargo.lock. Réseau externe `proxy_net` requis. Les bind mounts dans compose correspondent à ce VPS ; adapter les chemins sur un autre serveur. Pour une installation vierge, définir ADMIN_EMAIL et ADMIN_PASSWORD (12 caractères minimum) dans .env. Les comptes existants sont conservés, aucun compte par défaut n’est créé. JWT_SECRET et INTERNAL_TOKEN doivent être aléatoires, 32 caractères minimum ; sinon des secrets sont générés et persistés en base. Ne jamais publier .env ou les sauvegardes SQLite.

La migration crée `/data/disk_monitor.pre-rust-v2.db` via l’API de sauvegarde SQLite avant modification. Les anciennes tables et l’historique restent présents. Les anciennes routes de nettoyage manuelles exigent désormais un aperçu.

## Politique de nettoyage

- `safe` / `docker_prune` : tous les caches de builders locaux inutilisés depuis 24 h, images dangling de plus de 7 jours, fichiers des caches npm/pip non modifiés ET non consultés depuis 7 jours, vacuum des journaux archivés à 200 Mo. Les builders distants sont exclus.
- `docker_builder`, `docker_images`, `npm`, `pip`, `logs` : actions individuelles de cette politique.
- `docker_system_prune` : commande Docker native `docker system prune --force`, sur demande explicite. Supprime les conteneurs arrêtés, réseaux inutilisés, images dangling et caches de build ; ne supprime pas les volumes. Les conteneurs arrêtés perdent leur couche inscriptible.
- `docker_containers` : uniquement identifiants complets de conteneurs arrêtés sélectionnés. Revalidation, suppression sans force et sans suppression des volumes. La couche inscriptible est perdue.
- `docker_volumes` : uniquement noms sélectionnés de volumes locaux détachés sans options de stockage externes. Aperçu des labels et date de création ; revalidation avant suppression native Docker sans force. Cette action détruit les données. Un volume détaché n’est pas une preuve d’abandon du projet.

Aucune suppression générique de `/tmp`, projets, versions Node, VS Code, navigateurs, données d’agents ou fichiers containerd. Ces éléments apparaissent dans l’analyse pour permettre une décision informée. Les caches ne nécessitent pas de sauvegarde mais les prochaines installations/constructions peuvent être plus lentes. Les journaux archivés supprimés sont perdus. Les prochains accès de fichiers avec `relatime` peuvent ne pas être immédiatement visibles ; l’ancienneté est un critère de sélection, pas une preuve d’absence d’activité.

Le bind de la racine hôte est en lecture seule. Seuls les deux répertoires de cache et le journal possèdent des mounts d’écriture. Le socket Docker donne néanmoins des privilèges importants sur l’hôte : réserver le service aux administrateurs et protéger ses identifiants. L’application ne construit aucune commande shell à partir des requêtes. La suppression des caches utilise des chemins relatifs à des répertoires de capacité, ignore les liens symboliques et fichiers à plusieurs liens, et borne le parcours. Les scans `du` ne franchissent pas les systèmes de fichiers et les échecs sont affichés.

## API et automatisation

Connexion : `POST /auth/login` avec email/password ; utiliser le token retourné en `Authorization: Bearer …`. Sessions de 8 h et limitation globale des tentatives de connexion.

1. `GET /disks/stats`, `/disks/analysis`, `/disks/actions` : statistiques de l’hôte, inventaire Docker de tous les builders locaux, catalogue.
2. `POST /disks/cleanup/preview` avec `{"action":"npm","targets":[]}` : plan valable 10 minutes, formule de confirmation et détails.
3. `POST /disks/cleanup/execute` avec `{"plan_id":"…","confirmation":"NETTOYER"}`. Pour les actions sensibles, recopier la confirmation du plan incluant les cibles. Plan à usage unique ; exécutions sérialisées.
4. `GET /disks/history` : résultat de chaque étape, erreurs et gain réel mesuré. Le gain dépend des écritures concurrentes. Une interruption est signalée au redémarrage ; une suppression déjà réalisée ne peut être annulée.

`GET/POST /admin/policy` configure le scheduler intégré : enabled, threshold (50–98), interval_minutes (60–10080). Désactivé par défaut, il contrôle l’occupation chaque minute et applique uniquement `safe`. Le délai minimal entre essais persiste aux redémarrages. Ne pas multiplier les réplicas (verrou de nettoyage local au processus).

Les tâches Cronicle existantes restent accessibles par `POST /disks/cleanup/execute/cron`, avec `X-Internal-Token`. Seules les actions de la politique prudente sont autorisées. Les anciennes requêtes tmp/pnpm/nvm sont refusées explicitement. Configuration Cronicle conservée ; bouton Synchroniser met à jour les quatre événements Disk-Monitor sans toucher aux autres tâches. Cette synchronisation est explicite, les nouveaux horaires utilisent Africa/Lome. La synchronisation remplace les anciennes tâches tmp/pnpm par safe/npm. Le scheduler intégré peut être utilisé seul ; éviter d’activer simultanément les deux mécanismes.

## Vérification et retour arrière

`cargo test --locked` et `cargo clippy --locked -- -D warnings` (ou via l’image Rust indiquée dans Dockerfile). `GET /health` expose le runtime et la version, aucune donnée privée. Pour les tests réels de suppression, utiliser des ressources Docker temporaires identifiées explicitement.

Tests HTTP isolés : `docker compose -p disk-monitor-test -f compose.test.yml up -d --wait`, puis `python3 tests/smoke.py`, enfin `docker compose -p disk-monitor-test -f compose.test.yml down`. Les identifiants de test sont limités à ce service temporaire, lié à l’interface loopback. Le test crée uniquement des ressources `disk-monitor-smoke-*` puis les supprime. Le daemon doit posséder l’image `nginx:alpine`. La base et les caches de test sont en tmpfs. Les tests nécessitent un accès administrateur Docker.

Au déploiement de cette réécriture, l’image en service a été conservée sous le tag `disk-monitor-app:pre-rust-v2`. Pour revenir au service précédent, utiliser cette image avec la configuration compose de la révision Git précédente. Ne pas restaurer une base plus ancienne sans sauvegarder l’état courant. Les suppressions de données demandées au service ne sont pas annulables par un retour arrière de l’application.
