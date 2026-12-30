# Årets profet ✳

En sosial, årlig spådomskonkurranse for familie, venner og kolleger. Hver gruppe har egne årganger og spørsmål, men deltakeren får **én samlet svarrunde** på tvers av gruppene. Norsk grensesnitt, mobil først.

## Kjør med Docker

```sh
cp .env.example .env
# Sett Google OAuth-verdier og eventuelt SMTP i .env
docker compose up -d --build
docker compose logs -f profet
```

Appen lytter på `127.0.0.1:8083` på verten (containerens interne port er fortsatt 8080; vertsporten kan endres med HOST_PORT). Port 8083 er valgt for å unngå kollisjon med Julebord (8080), Mealie (8081) og Mealie MCP (8082). Bruk eksisterende HTTPS-reverse proxy mot porten. For containerbasert proxy må den i stedet ha tilgang til tjenesten på et delt Docker-nettverk. URL-en er `https://profet.langøy.com` (ASCII/IDNA: `https://profet.xn--langy-yua.com`). DNS og TLS må konfigureres på verten; Compose oppretter ikke disse.

### Eksisterende installasjoner på skygut

Dersom `.env` ble opprettet før standardporten ble endret, erstatt `HOST_PORT=8080` med `HOST_PORT=8083` i den lokale filen. Behold øvrige verdier. For en eksisterende Nginx-systemtjeneste kan du kjøre:

```sh
bash scripts/setup-proxy.sh
```

Skriptet bruker 8083 som standard og endrer ikke andre tjenesters proxyoppsett.

SQLite ligger i det persistente Docker-volumet `profet-data`. Ta konsistente sikkerhetskopier av SQLite-databasen (bruk SQLite backup API eller stopp tjenesten før kopiering); ikke bare kopier en åpen databasefil. Kjør én app-instans per database.

### Google SSO

Lag en OAuth 2.0-klient av typen Web application i Google Cloud-konsollen. Konfigurer samtykkeskjerm med scopes openid, email, profile. Legg inn:

- Authorized JavaScript origin, hvis konsollen ber om det: `https://profet.xn--langy-yua.com`
- Authorized redirect URI: `https://profet.xn--langy-yua.com/auth/google/callback`
- Client ID og client secret i `.env`.

Appen kan bare godta den eksplisitte BASE_URL-opprinnelsen for skriveoperasjoner. Bruk samme kanoniske URL fra nettleseren. Hvis OAuth-appen er i testmodus, legg til relevante testbrukere eller publiser samtykkeappen når den skal brukes av andre. Ikke legg secrets i Git.

### E-post

E-postadresser hentes fra bekreftede Google-profiler. For å aktivere påminnelser fyller du ut SMTP_HOST, SMTP_PORT (587 som standard), SMTP_USER, SMTP_PASSWORD og MAIL_FROM (f.eks. `Årets profet <profet@eksempel.no>`). SMTP bruker STARTTLS. SMTP er valgfritt, og brukere kan deaktivere påminnelser. Appen sjekker hvert 15. minutt og samler påminnelser som er aktuelle samtidig. Åpning og svarfrist følger hver gruppes faktiske frister, og hver hendelse dedupliseres. Invitasjoner er delbare lenker, ikke automatiske e-poster. Ved SMTP-feil prøves det igjen; ved krasj mellom SMTP-aksept og loggskriving kan en melding sendes på nytt.

### Lokal utvikling

```sh
export BASE_URL=http://localhost:8080
export DEMO_MODE=true
cargo run
# For Docker: sett BASE_URL=http://localhost:8083, HOST_PORT=8083
# og DEMO_MODE=true i .env, deretter docker compose up --build.
```

Demo gir tre lokale testidentiteter. Ikke eksponer demo på et offentlig nettverk; den er kun tillatt med lokal BASE_URL. Normal drift bruker bare Google. Appen bruker serverens klokke og Europe/Oslo; test av andre faser gjøres i domenetestene.

## Slik fungerer konkurransen

| Fase (årgang 2027) | Regel |
| --- | --- |
| Frem til 25.01.2027 kl. 00:00 (standard) | Alle gruppemedlemmer kan foreslå spørsmål og utpeke en dommer. Gruppeadmin godkjenner/avslår. |
| Fra 30.12.2026 til 01.02.2027 kl. 00:00 (standard) | Godkjente spørsmål åpner og kan besvares. Logg inn én gang, besvar alle grupper samlet, og endre svar frem til hver gruppes frist. |
| 01.02.2027 kl. 00:00 (standard) | Spådommene låses på serveren. Andre deltakere og dommere får ikke tilgang til individuelle svar. |
| 29.–31.12.2027 | Dommeren registrerer fasit med begrunnelse/kilde; kan korrigere før publisering. |
| Fra 01.01.2028 | Fasit og gruppetopplister blir synlige. Ikke avgjorte spørsmål kan suppleres av dommeren, men publisert fasit er låst. |

Ved opprettelse av en gruppe eller årgang kan administrator velge egne tidspunkt for forslagsfrist, svaråpning og svarfrist (Europe/Oslo). De kan endres før svarfristen, men svaråpningen kan ikke flyttes etter at runden har åpnet. Nye spørsmål kan godkjennes under svarrunden hvis forslagsfristen ikke er passert; allerede godkjente spørsmål kan ikke trekkes tilbake. Når svarfristen passeres er årgangen forseglet. Fra 2028 er standard svarvindu igjen 30.–31. desember før årgangen, men kan tilpasses. Eksisterende 2027-årganger uten egendefinerte frister bruker de nye januarstandardene uten å miste data.

Hver årgang tilhører én gruppe; en bruker kan være medlem av mange grupper. Admin kan opprette ny årgang i samme gruppe. Invitasjonslenker er gjenbrukbare i 30 dager og skal bare deles med ønskede deltakere.

Spørsmålstyper: ja/nei, flervalg, tall (valgfri forhåndsbestemt toleranse), fritekst med dommergodkjente alternative skrivemåter skilt med `|`. Alle avgjorte spørsmål teller ett poeng. Ubesvarte/feil gir 0; deltakere uten noen svar er utelatt fra topplisten. Topplisten er per gruppe/årgang, lik poengsum gir delt plass. Uavklarte spørsmål regnes ikke før fasit er satt; UI markerer ufullstendige resultater. Deltakere ser egne svar, ikke andre deltakeres individuelle svar.

## Teknikk

- Rust / Axum / Tokio, HTML/CSS og lett klient-JavaScript uten npm-bundling.
- SQLx / SQLite i WAL-modus med migrasjon ved oppstart.
- Google OAuth authorization-code med PKCE, engangs state og bekreftet e-post. SHA-256-hash av sesjons- og invitasjonstokens; HttpOnly/SameSite/Secure-cookie i produksjon.
- Medlemskap kontrolleres server-side på gruppeoperasjoner, administrasjon krever adminrolle og fasit krever utpekt dommer. Skriveoperasjoner krever korrekt Origin. Frister valideres server-side, og svarpakken lagres transaksjonelt.
- Valgfri SMTP-worker i samme container. Enkelt å drifte uten ekstern database, Redis eller Node-runtime.
- CI med Rust-tester og Docker-build. Vanlige utdaterte CI-kjøringer kanselleres; manuelle kjøringer er separate.

```sh
cargo test
node tests/client-smoke.cjs
python3 tests/schema.py
docker build -t aaretsprofet:local .
```

## Neste steg

- Flere identitetsleverandører via OpenID Connect og eksplisitt sikker kontokobling.
- Gruppeadministrasjon (overføring av adminrolle, fjerne medlemmer, tilbakekalle invitasjoner og bytte dommer med logg).
- Personvernside med dataeksport, sletting og oppbevaringsregler.
- E-postinvitasjoner, påminnelse før forslag stenger, og formell publisering av samlet resultat når alle fasiter er klare.
- Visuelle nettlesertester; test produksjons-OAuth og SMTP før invitasjoner sendes. Rust-integrasjonstesten simulerer årsfaser og flergruppeinnsending. Rate limiting og overvåking på reverse proxy.
