# Disk Monitor 2 — Rust

Service de surveillance du VPS, interface française sur `https://stat.it-sefako.com`. Backend Rust/Axum, interface statique embarquée dans le binaire, SQLite existant conservé. Aucun runtime Python ou JavaScript requis côté serveur.

## Interface mobile

Interface claire, navigation inférieure sur téléphone et barre latérale sur ordinateur. La Vue d’ensemble rassemble les statistiques, les actions Docker, le bouton d’analyse et son inventaire ; Activité et Paramètres restent accessibles séparément. Les champs de connexion sont adaptés au clavier mobile ; le mot de passe peut être affiché. Les ressources et leurs tailles sont présentées dans une liste compacte.

Chaque action ouvre une console intégrée à sortie contrôlée : la commande autorisée est affichée, un aperçu serveur à usage unique est préparé, puis une confirmation exacte est requise. Elle ne fournit pas de shell arbitraire. Après analyse, plusieurs conteneurs arrêtés, images dangling, volumes détachés, sauvegardes identifiées, caches de builders et dossiers mesurés peuvent être sélectionnés et traités dans un même plan ; chaque ressource est revérifiée avant sa commande. Les tags signalent l’état Docker et les labels Compose détectés, mais ne peuvent pas confirmer l’usage par un fichier de projet hors Docker. Aucun nettoyage ne démarre à la connexion. CSS et JavaScript sont servis par Rust sous `/assets/`, sans dépendance externe, et embarqués dans le binaire : reconstruire l’image après toute modification de `static/`.

Une image `<none>:<none>` peut encore être utilisée par un conteneur. L’analyse affiche son identifiant et les conteneurs qui la référencent ; sa suppression individuelle est désactivée tant qu’un conteneur l’utilise ou que cette vérification est indisponible. Le serveur revérifie les références à l’aperçu et juste avant l’exécution.

Tests de navigateur : `NODE_PATH=/chemin/vers/node_modules node tests/ui.cjs`, avec Playwright et Chromium installés. Ils utilisent des réponses API simulées (aucune suppression réelle) et vérifient les écrans 320, 390, 768 et 1440 pixels. Captures dans `/tmp/disk-monitor-ui` (configurable avec UI_ARTIFACTS).

## Installation

Depuis ce répertoire, lancer le déploiement guidé :

```bash
chmod +x deploy.sh
./deploy.sh
```

Le script vérifie Docker/Compose, propose de créer le réseau externe `proxy_net` s'il manque, puis demande l'e-mail et le mot de passe admin de façon interactive sur une installation vierge. Il crée `.env` avec des secrets aléatoires et des permissions privées, valide la configuration Compose, construit l'image et attend le healthcheck du service. Le mot de passe doit contenir au moins 12 caractères. Lors des mises à jour, il réutilise le `.env` et le volume existants : les comptes et données sont conservés. Les bind mounts de `docker-compose.yml` correspondent à ce VPS ; adapte-les sur un autre serveur. Ne publie jamais `.env` ni les sauvegardes SQLite.

Le dépôt occupe très peu de place. L'image Docker contient le binaire Rust, Docker CLI, Buildx et `journalctl`, nécessaires aux contrôles et nettoyages proposés. Le cache de construction Docker est partagé entre projets : `docker system df` le mesure globalement, sans l'attribuer à Disk Monitor. L'interface permet de supprimer les caches inutilisés après aperçu et confirmation ; conserver les volumes de données et les images des conteneurs actifs.

La migration crée `/data/disk_monitor.pre-rust-v2.db` via l’API de sauvegarde SQLite avant modification. Les anciennes tables et l’historique restent présents. Les anciennes routes de nettoyage manuelles exigent désormais un aperçu.

## Politique de nettoyage

- `safe` / `docker_prune` : tous les caches de builders locaux inutilisés depuis 24 h, images dangling de plus de 7 jours, fichiers des caches npm/pip non modifiés ET non consultés depuis 7 jours, vacuum des journaux archivés à 200 Mo. Les builders distants sont exclus.
- `docker_builder`, `docker_images`, `npm`, `pip`, `logs` : actions individuelles de cette politique.
- `docker_system_prune` : commande Docker native `docker system prune --force`, sur demande explicite. Supprime les conteneurs arrêtés, réseaux inutilisés, images dangling et caches de build ; ne supprime pas les volumes. Les conteneurs arrêtés perdent leur couche inscriptible.
- `docker_system_prune_all` : ajoute la suppression de toutes les images non utilisées par un conteneur. Les volumes restent conservés ; les images pourront être retéléchargées.
- `docker_builder_prune_all` : exécute `docker builder prune --all --force` pour supprimer tout le cache de build inutilisé du builder par défaut. Les images, conteneurs, volumes et fichiers du projet restent intacts ; les prochaines constructions peuvent être plus lentes.
- `docker_containers` : uniquement identifiants complets de conteneurs arrêtés sélectionnés. Revalidation, suppression sans force et sans suppression des volumes. La couche inscriptible est perdue.
- `docker_volumes` : uniquement noms sélectionnés de volumes locaux détachés sans options de stockage externes. Aperçu des labels et date de création ; revalidation avant suppression native Docker sans force. Cette action détruit les données. Un volume détaché n’est pas une preuve d’abandon du projet.
- `backup_file` : suppression individuelle ou groupée de fichiers de sauvegarde identifiés : archives ADE sous `/var/backups/ade/anciens-dossiers-*/dossiers.tar.zst` et `/backups/ade-backup-*.tar.gz`, sauvegardes Omniroute `db_*_pre-migration.sqlite`, ancienne base `/data/disk_monitor.pre-rust-v2.db`, et copies système `dpkg.*`, `apt.extended_states.*` et `alternatives.tar.*` directement sous `/var/backups`. Taille, date, provenance et statut de la copie système la plus récente sont affichés ; le fichier est revérifié avant suppression. La base active `disk_monitor.db` et les fichiers système hors de cette liste sont exclus. Une sauvegarde supprimée ne peut plus servir à restaurer les données ; certaines copies système seront recréées par leurs tâches planifiées.

Les dossiers lourds directement sous `/tmp`, `/opt`, `/root`, `/var/lib` et `/var/log` peuvent être supprimés individuellement après mesure, aperçu à usage unique et saisie du chemin exact. La suppression est définitive ; vérifier qu’un dossier temporaire, de projet ou de données n’est plus utilisé. Les chemins Docker, containerd, systemd, APT, journald, les clés SSH et l’application en cours sont protégés. Les caches ne nécessitent pas de sauvegarde mais les prochaines installations/constructions peuvent être plus lentes. Les journaux archivés supprimés sont perdus ; les prochains accès avec `relatime` peuvent ne pas être immédiatement visibles.

Le bind de la racine hôte reste en lecture seule ; `/tmp`, `/opt`, `/root`, `/var/lib` et `/var/log` sont aussi montés en écriture pour les dossiers mesurés, et `/var/backups` est monté séparément pour les sauvegardes identifiées. L’application n’expose aucun shell libre : elle n’accepte que des actions répertoriées, valide les chemins, revalide taille et type avant suppression, et utilise des commandes sans shell. Le socket Docker donne des privilèges importants sur l’hôte ; réserver le service aux administrateurs et protéger ses identifiants. La suppression des caches utilise des chemins relatifs à des répertoires de capacité, ignore les liens symboliques et fichiers à plusieurs liens, et borne le parcours. Les scans `du` ne franchissent pas les systèmes de fichiers et les échecs sont affichés.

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
