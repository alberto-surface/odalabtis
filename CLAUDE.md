# Odalabtis

App Tauri 2 (Rust + SQLite) + React 19/TypeScript che collega task Asana a
PR GitHub e aggiorna i task quando cambiano le label delle PR.
Prima di modificare qualcosa leggere [PROPOSTA.md](PROPOSTA.md): requisiti,
architettura, decisioni prese e domande aperte.

## Comandi

```bash
npm test                                # cargo test (logica Rust)
npm run build                           # tsc + vite
npm run tauri dev                       # app di sviluppo
npm run tauri build -- --bundles deb    # pacchetto .deb
```

## Convenzioni

- Interfaccia e messaggi in italiano; commenti nel codice in inglese.
- Tutte le chiamate HTTP in Rust (`github/`, `asana/`); i token non passano
  mai al frontend.
- Tutto l'SQL in `src-tauri/src/store.rs` (più `config.rs` per la tabella
  config), ciascuna funzione con un test su database in memoria
  (`db::memory()`). `commands.rs` delega e basta.
- SQL di progetti, label dei repo e regole in `projects.rs`, stesso schema
  (funzione + test in memoria).
- Logica pura separata e testata: `diff.rs` (cambi label/stato),
  `refs.rs` (riconoscimento PR, repo, task, `.gitmodules`), `rules.rs`
  (tipo `Action`, template dei commenti).
- Log tecnico e pulizia per anzianità in `applog.rs`; scrivere nel log non
  fa mai fallire chi chiama. Da `commands.rs` usare `log(&db, …)` solo
  senza tenere il lock del DB (il Mutex non è rientrante).
- Notifiche desktop in `notify.rs` (`summary` puro e testato, `send`):
  una per giro, inviata da `poller::run` dopo il report.
- Le azioni Asana si pianificano in `poller::ingest` (stessa transazione
  dell'evento) e si eseguono in `actions.rs` a fine giro.
- Migrazioni in `db.rs`: solo nuove voci numerate, mai modificare le
  esistenti.
- Argomenti `invoke` in camelCase dal TS, snake_case in Rust (Tauri converte).
- Il poller emette l'evento `poll-status`; la UI ricarica le liste quando un
  giro termina.
- La versione va cambiata in `package.json`, `src-tauri/Cargo.toml` e
  `src-tauri/tauri.conf.json` (poi `npm install --package-lock-only`).
- L'utente fa i commit da sé: non committare se non lo chiede.
