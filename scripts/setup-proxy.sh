#!/usr/bin/env bash
# Set up Årets profet behind the existing host Nginx on skygut.
set -Eeuo pipefail

DOMAIN=profet.xn--langy-yua.com
PORT="${1:-8083}"
SITE=/etc/nginx/sites-available/profet
ENABLED=/etc/nginx/sites-enabled/profet

die() { printf 'FEIL: %s\n' "$*" >&2; exit 1; }
[[ "$PORT" =~ ^[0-9]{1,5}$ ]] && (( 10#$PORT >= 1024 && 10#$PORT <= 65535 )) || die "Ugyldig lokal port."
PORT=$((10#$PORT))
cd "$(dirname "${BASH_SOURCE[0]}")/.."
[[ -f compose.yaml && -f .env.example ]] || die "Kjør skriptet fra Profet-repoet."

for cmd in docker curl python3 sudo getent systemctl; do
    command -v "$cmd" >/dev/null || die "Mangler $cmd."
done
docker compose version >/dev/null
sudo -v
sudo sh -c 'command -v nginx >/dev/null && command -v certbot >/dev/null' || die "Nginx eller Certbot mangler."
sudo systemctl is-active --quiet nginx || die "Nginx kjører ikke som systemtjeneste. Ikke start en ny proxy før oppsettet er avklart."
sudo nginx -t
getent ahosts "$DOMAIN" >/dev/null || die "DNS for $DOMAIN er ikke tilgjengelig. Pek DNS til samme IP som Julebord først."

# Never replace an existing, potentially customized (or TLS-enabled) vhost.
if sudo test -L "$SITE"; then die "Uventet symlink: $SITE."; fi
if sudo test -e "$SITE"; then
    sudo grep -Fq "server_name $DOMAIN;" "$SITE" || die "Eksisterende $SITE bruker et annet domene. Kontroller manuelt."
    sudo grep -Fq "proxy_pass http://127.0.0.1:$PORT;" "$SITE" || die "Eksisterende $SITE bruker annen upstream. Kontroller manuelt."
fi
if sudo test -L "$ENABLED"; then
    [[ "$(sudo readlink -f "$ENABLED")" == "$SITE" ]] || die "Uventet symlink: $ENABLED."
elif sudo test -e "$ENABLED"; then
    die "$ENABLED finnes, men er ikke en symlink. Kontroller manuelt."
fi

# Preserve all OAuth/SMTP settings and other environment variables.
python3 - "$DOMAIN" "$PORT" <<'PY'
from pathlib import Path
import os, re, sys, tempfile

domain, port = sys.argv[1:]
p = Path(".env")
if p.is_symlink():
    raise SystemExit(".env er en symlink; oppdater manuelt.")
text = p.read_text() if p.exists() else Path(".env.example").read_text()
values = {"BASE_URL": f"https://{domain}", "HOST_PORT": port, "DEMO_MODE": "false"}
seen = set()
lines = []
for line in text.splitlines():
    m = re.match(r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=", line)
    key = m.group(1) if m else None
    if key in values:
        if key not in seen:
            lines.append(f"{key}={values[key]}")
            seen.add(key)
    else:
        lines.append(line)
for key, value in values.items():
    if key not in seen:
        lines.append(f"{key}={value}")
fd, tmp = tempfile.mkstemp(prefix=".env.profet-", dir=".")
try:
    with os.fdopen(fd, "w") as f:
        f.write("\n".join(lines) + "\n")
    os.replace(tmp, p)
finally:
    if os.path.exists(tmp):
        os.unlink(tmp)
PY

export HOST_PORT="$PORT"
printf '\nStarter Årets profet på port %s ...\n' "$PORT"
docker compose up -d --build profet
for ((i=1; i<=30; i++)); do
    if curl -fsS --max-time 3 "http://127.0.0.1:$PORT/health" >/dev/null 2>&1; then
        break
    fi
    if (( i == 30 )); then
        docker compose ps
        die "Appen svarer ikke på /health. Se docker compose logs profet."
    fi
    sleep 2
done

# Create just this app's Nginx site. Existing working sites are left alone.
new_site=0
new_link=0
if ! sudo test -e "$SITE"; then
    sudo tee "$SITE" >/dev/null <<NGINX
server {
    listen 80;
    server_name $DOMAIN;
    access_log off;

    location / {
        proxy_pass http://127.0.0.1:$PORT;
        proxy_set_header Host \$host;
        proxy_set_header X-Forwarded-Proto \$scheme;
        proxy_set_header X-Forwarded-For \$remote_addr;
    }
}
NGINX
    new_site=1
fi
if ! sudo test -L "$ENABLED"; then
    sudo ln -s "$SITE" "$ENABLED"
    new_link=1
fi
if ! sudo nginx -t; then
    if (( new_link )); then sudo rm -- "$ENABLED"; fi
    if (( new_site )); then sudo rm -- "$SITE"; fi
    die "Nginx-konfigurasjon feilet; ny konfigurasjon er rullet tilbake."
fi
sudo systemctl reload nginx

# Reuse the server's existing Certbot account. If prompted, complete
# Certbot's own interactive registration; do not silently accept new terms.
sudo certbot --nginx -d "$DOMAIN" --redirect --keep-until-expiring
sudo nginx -t
curl -fsS --max-time 10 --resolve "$DOMAIN:443:127.0.0.1" "https://$DOMAIN/health" >/dev/null

printf '\nOK! https://profet.langøy.com (HTTPS og helse sjekket lokalt)\n'
printf 'Google callback: https://%s/auth/google/callback\n' "$DOMAIN"
printf 'Sett GOOGLE_CLIENT_ID og GOOGLE_CLIENT_SECRET i .env hvis det ikke er gjort.\n'
