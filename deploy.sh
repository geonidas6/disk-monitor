#!/usr/bin/env bash
set -Eeuo pipefail
cd -- "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")"
fail() { printf 'Erreur : %s\n' "$*" >&2; exit 1; }
command -v docker >/dev/null || fail "Docker est requis."
command -v openssl >/dev/null || fail "openssl est requis."
docker compose version >/dev/null 2>&1 || fail "Docker Compose v2 est requis."
docker info >/dev/null 2>&1 || fail "Accès au daemon Docker impossible."
if ! docker network inspect proxy_net >/dev/null 2>&1; then
  read -r -p "Le réseau proxy_net manque. Le créer ? [o/N] " answer
  [[ "$answer" =~ ^[oOyY]$ ]] || fail "Réseau proxy_net requis."
  docker network create proxy_net >/dev/null
fi
if [[ ! -f .env ]]; then
  read -r -p "E-mail administrateur : " email
  [[ "$email" =~ ^[^[:space:]@]+@[^[:space:]@]+\.[^[:space:]@]+$ ]] || fail "E-mail invalide."
  read -r -s -p "Mot de passe administrateur (12 caractères minimum) : " password; printf '\n'
  (( ${#password} >= 12 )) || fail "Mot de passe trop court."
  read -r -s -p "Confirme le mot de passe : " confirm; printf '\n'
  [[ "$password" == "$confirm" ]] || fail "Les mots de passe diffèrent."
  umask 077
  {
    printf 'ADMIN_EMAIL=%s\n' "$email"
    printf 'ADMIN_PASSWORD=%s\n' "$password"
    printf 'JWT_SECRET=%s\n' "$(openssl rand -hex 32)"
    printf 'INTERNAL_TOKEN=%s\n' "$(openssl rand -hex 32)"
  } > .env
  chmod 600 .env
  unset password confirm
else
  chmod 600 .env
  grep -q '^ADMIN_EMAIL=.' .env || fail "ADMIN_EMAIL manque dans .env."
  pw="$(sed -n 's/^ADMIN_PASSWORD=//p' .env | head -n1)"
  (( ${#pw} >= 12 )) || fail "ADMIN_PASSWORD doit avoir au moins 12 caractères."
  unset pw
fi
docker compose config --quiet
docker compose up -d --build --wait --wait-timeout 180
printf '\nÉtat du déploiement :\n'
docker compose ps
