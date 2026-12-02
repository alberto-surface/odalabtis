# Odalabtis — proposta tecnica

App desktop locale che **collega task Asana a pull request GitHub** e tiene
aggiornati i task quando le PR cambiano: a una cadenza configurabile
controlla le label (e lo stato) delle PR seguite e, secondo regole definite
dall'utente, commenta il task Asana o ne cambia una proprietà.

Stack ereditato da `asananana` / `im-promptu`: Tauri 2 + React 19 + Vite +
TypeScript, backend Rust con SQLite. **Tutte le chiamate HTTP stanno in
Rust** (`reqwest`): i token non entrano mai nel webview, niente CORS, e il
controllo periodico gira in un task Tokio indipendente dalla UI.

---

## 1. Lettura dei requisiti

| # | Requisito | Come lo interpreto |
|---|---|---|
| R1 | App Tauri, gira in locale, diventa `.deb` o eseguibile per altre piattaforme | Nessun server. Bundle `deb` + `appimage` su Linux; `msi` e `dmg` si producono solo compilando su Windows/macOS (in pratica: GitHub Actions con `tauri-action`). |
| R2 | Impostazioni con i dati per GitHub e Asana | Due token (GitHub PAT, Asana PAT) nel portachiavi di sistema come in asananana, workspace Asana, cadenza. Per GitHub anche "usa il token di `gh`", comodo su una macchina da sviluppatore. |
| R3 | Inserire o scegliere un task Asana e associarlo a una PR | "Scegliere": ricerca per nome (typeahead) o incolla link. "Inserire": creare un task nuovo dall'app (riuso del compositore di asananana) → milestone successiva. |
| R4 | La PR può avere PR collegate, linkate nella descrizione e riconoscibili da label | Le PR citate nella descrizione della PR principale diventano "PR collegate" del collegamento e vengono seguite anche loro. Il ruolo delle label su questo punto è da chiarire (vedi domande). |
| R5 | A cadenza configurabile (5, 10 min…) controllare se le label sono cambiate rispetto alla volta precedente | Snapshot delle label per PR nel DB; a ogni giro diff con lo snapshot precedente → eventi. Rilevo anche i cambi di stato (bozza / aperta / chiusa / mergiata): costano zero e quasi certamente serviranno. |
| R6 | Nei casi descritti aggiornare il task Asana con un commento o cambiando una proprietà | Motore di **regole**: evento (label X aggiunta/tolta, PR mergiata, …) → azione Asana (commento da template, campo custom, sezione, completamento). I casi concreti sono da definire. |

---

## 2. Architettura

```
┌──────────── webview (React) ────────────┐
│ Collegamenti · Attività · Impostazioni   │
└───────────────┬─────────────────────────┘
                │ invoke() / evento "poll-status"
┌───────────────┴──── Rust ───────────────────────────────────┐
│ commands.rs   → solo deleghe                                 │
│ poller.rs     → scheduler + ingest (diff → eventi)           │
│ diff.rs       → confronto label/stato (puro, testato)        │
│ refs.rs       → riconoscimento PR e task in testo libero     │
│ store.rs      → tutto l'SQL (test su DB in memoria)          │
│ github/ asana/→ client HTTP                                  │
│ secret.rs     → token nel keyring (fallback DB, dichiarato)  │
└──────────────────────────────────────────────────────────────┘
          SQLite: ~/.local/share/com.odalabtis.app/odalabtis.db
```

### Scheduler

Un task Tokio si sveglia ogni 15 s e parte quando `ultimo giro + cadenza`
è passato. Con questo schema non servono casi speciali per: cadenza
cambiata in Impostazioni, "Controlla ora" (che sposta in avanti il giro
successivo), PC che esce dalla sospensione. I giri non si sovrappongono.

### Costo su GitHub

Una chiamata REST per PR per giro (`GET /repos/{o}/{r}/pulls/{n}`), con
**ETag / `If-None-Match`**: se la PR non è cambiata GitHub risponde 304,
che non consuma rate limit. Anche senza ETag: 30 collegamenti × 3 PR ogni
5 minuti = ~1.100 chiamate/ora, sotto il limite di 5.000. Su 401 o rate
limit esaurito il giro si ferma subito invece di fallire PR per PR.

### Baseline

La prima lettura di una PR fissa la situazione di partenza e **non**
genera eventi: collegare una PR che ha già 4 label non deve far partire 4
azioni su Asana. Da lì in poi ogni differenza è un evento.

### App chiusa

Il controllo gira solo mentre l'app è aperta. Al riavvio il confronto è
con l'ultimo snapshot, quindi i cambi avvenuti nel frattempo vengono
comunque rilevati (si perde solo un "aggiunta e poi tolta" intermedio).
Per non dipendere dalla finestra aperta: tray + avvio automatico (M3).

---

## 3. Modello dati

```sql
config(key, value)                       -- cadenza, workspace, identità
prs(id, owner, repo, number,             -- una riga per PR vista, condivisa
    title, html_url, state, author,      --   tra collegamenti
    labels JSON,                         -- NULL = mai letta (nessuna baseline)
    etag, checked_at, error)
links(id, pr_id, asana_task_gid,         -- il collegamento fatto dall'utente
      asana_task_name, asana_permalink,
      active, created_at)
link_related(link_id, pr_id,             -- PR collegate al collegamento
             source 'body'|'manual')     --   'body' riallineate dalla descrizione
events(id, at, link_id, pr_id,           -- cosa è cambiato, per collegamento
       role 'main'|'related',
       kind, value, previous)
```

Migrazione 2 (progetti e regole):

```sql
projects(id, name, asana_project_gid, asana_project_name)
project_repos(project_id, owner, repo, is_main, position)  -- PK (owner, repo)
repo_labels(owner, repo, name, color, description)         -- cache da GitHub
repo_label_sync(owner, repo, synced_at, error)
label_rules(project_id, label, on_change 'added'|'removed', action JSON)
actions(id, event_id UNIQUE, task_gid, action JSON, summary,
        status 'dry_run'|'pending'|'done'|'failed', attempts, error)
```

Migrazione 3 (archivio): `links.archived_at`, `links.archive_hold`.
Migrazione 4: `state_rules(project_id, state, action JSON, archive)`.
Migrazione 5: `logs(at, level 'info'|'warn'|'error', source, message)`,
`config.retention_days`.
Migrazione 6: `link_related_excluded(link_id, pr_id)`.
Migrazione 7: `project_asana_projects(project_id, asana_project_gid, name, position)`
al posto delle colonne su `projects`; `links.asana_project_gid/name`.
Migrazione 8: `links.task_missing_at`.

Gli eventi sono **per collegamento** e non per PR, perché è l'unità su cui
agiranno le regole: la stessa label su una PR condivisa aggiorna due task
diversi.

---

## 4. PR collegate

Oggi riconosco nella descrizione della PR principale:

- URL completi `https://github.com/owner/repo/pull/123`
- forma breve `owner/repo#123`

Non riconosco `#123` da solo: è altrettanto spesso una issue. Si può
aggiungere se nel vostro flusso è la norma (vedi domande). La lista si
riallinea a ogni lettura della PR principale: se un link viene tolto dalla
descrizione, la PR collegata esce dal collegamento (ed è un evento).
Da "Modifica" sulla scheda si aggiungono PR collegate a mano
(`source = 'manual'`: restano finché non le togli, qualunque cosa dica la
descrizione) e si tolgono quelle che non servono. Una PR citata nella
descrizione e tolta a mano finisce in `link_related_excluded`, così il
riallineamento successivo non la rimette.

---

## 5. Progetti e regole (decisioni del 2 dic 2026)

| # | Domanda | Risposta |
|---|---|---|
| D1 | Da dove vengono le label? | Da GitHub, per il repo principale **e** per i sub repo (submodule). |
| D2 | Come si raggruppano i repo? | Un **progetto** in Impostazioni: repo principale + elenco sub repo (link GitHub o `owner/repo`; "Rileva submodule" li legge da `.gitmodules`). Un repo sta in un solo progetto. |
| D3 | Cosa significa "da → a"? | **Per label**: un'azione quando passa da assente a presente (*compare*) e una quando passa da presente ad assente (*sparisce*). Default `noop`. |
| D4 | Progetto Asana? | ~~Uno per progetto~~ → rivisto in D10. |
| D5 | Modalità prova? | Sì, globale, attiva di default su una nuova installazione. |
| D7 | Azioni sugli stati GitHub? | Sì, per progetto: un'azione quando la PR entra in **bozza**, **aperta** (pronta per la review o riaperta), **chiusa** (senza merge), **mergiata**. Ogni stato ha anche il flag **Archivia**: il collegamento va in archivio quando tutte le sue PR sono in uno stato con il flag. Default: mergiata e chiusa (la regola di D6); repo fuori da ogni progetto usano lo stesso default. |
| D8 | Log? | Due registri: **Attività** (cambi delle PR e azioni Asana) e **Log** tecnico (errori GitHub/Asana, azioni eseguite o fallite, archiviazioni, collegamenti, progetti, impostazioni). Un controllo senza novità non scrive nulla. Entrambi si cancellano dopo **N giorni** (default 30), all'avvio e una volta al giorno; gli eventi con un'azione ancora in attesa non vengono mai cancellati. |
| D9 | Collegamenti modificabili? | Sì: cambio del task Asana (le azioni in attesa lo seguono, quelle eseguite no), PR collegate aggiunte a mano, PR collegate tolte (se citate nella descrizione restano "escluse" e si possono rimettere). La PR principale **non** si cambia: si elimina e si ricrea il collegamento. |
| D10 | Progetti Asana (rivede D4) | Un progetto dell'app (es. Gescat) spazia su **più progetti Asana**. Il progetto Asana del **collegamento** si sceglie **sempre a mano** tra quelli del progetto (preselezionato se è uno solo; modificabile da «Modifica»). «Sposta in sezione» ha **una sezione per progetto Asana** («non spostare» ammesso); scegliendone una, gli altri progetti si precompilano con la sezione dallo stesso nome. «Imposta campo» offre i campi a tendina di tutti i progetti (i campi sono dello workspace). |
| D11 | Task Asana eliminato? | Nessuna verifica periodica. Quando un'azione fallisce con 404/400 si chiede ad Asana `GET /tasks/{gid}`: il task è "eliminato" **solo** se la risposta è un 404 con il corpo d'errore JSON di Asana (non un proxy, non la rete). Allora i collegamenti con quel task vengono segnati (`links.task_missing_at`), le azioni in attesa falliscono subito e le nuove vengono registrate come fallite senza invio. Si sblocca cambiando task o con «Verifica di nuovo». |
| D12 | Notifiche desktop? | Sì, attive di default e disattivabili: **una per controllo** che trova cambiamenti (o archivia collegamenti), mai una per evento. Righe raggruppate per task e PR, al massimo 5, poi «…e altri N». Le azioni fatte dall'utente nell'app non notificano. |
| D6 | Quando smette di essere seguito un collegamento? | Quando **tutte** le sue PR (principale + collegate) sono mergiate o chiuse va in **archivio** e non viene più controllato. Finché non lo sono resta in corso, con lo stato di ogni PR e il conteggio "n/m concluse". |

### Flusso

1. Una PR cambia label → evento per ogni collegamento che la segue.
2. Il repo della PR (principale o sub repo) individua il progetto → regola
   `(label, compare|sparisce)`. Le label della PR e della regola si
   confrontano senza distinguere maiuscole e minuscole.
3. Se c'è una regola diversa da noop, l'azione viene **pianificata** nella
   stessa transazione dell'evento, con il template già risolto: quello che
   Attività mostra è esattamente quello che verrà eseguito.
4. A fine giro le azioni `pending` partono verso Asana; un errore viene
   ritentato ai giri successivi fino a 5 volte, poi `failed`. In modalità
   prova le azioni restano `dry_run` e non partono mai, neanche quando la
   modalità prova viene spenta dopo.

### Azioni

| Azione | API Asana |
|---|---|
| noop | — (non viene salvata: nessuna regola = noop) |
| commento (template) | `POST /tasks/{gid}/stories` |
| imposta campo custom (enum) | `PUT /tasks/{gid}` `custom_fields` |
| sposta in sezione (una sezione per progetto Asana; si usa quella del progetto del collegamento) | `POST /sections/{gid}/addTask` |
| completa / riapri | `PUT /tasks/{gid}` `completed` |

Variabili nei commenti: `{label}`, `{pr}`, `{pr_title}`, `{pr_url}`,
`{repo}`, `{author}`, `{stato}`. Commenti e modifiche risultano fatti dal
proprietario del PAT Asana. Le label con una regola che spariscono da
GitHub restano visibili nella tabella, segnalate.

Gli stati hanno la loro tabella di regole (D7), con le stesse azioni e
in più la variabile `{stato_precedente}`. Review (approvata / modifiche
richieste) e check della CI non sono stati della PR ma segnali a parte:
si possono aggiungere allo stesso modo.

### Archivio

- "Concluso" = stato con il flag Archivia nel progetto del repo della PR.
- Una PR mergiata non si riapre; una chiusa sì. Gli archiviati però non
  vengono più controllati: se una PR chiusa viene riaperta dopo
  l'archiviazione, il collegamento si ripristina a mano (deciso: è un caso
  raro, niente controllo periodico sugli archiviati).
- Le PR chiuse (non mergiate) hanno il pulsante **Riapri**: riapre la PR su
  GitHub (`PATCH /pulls/{n}` `state=open`, serve il permesso di scrittura
  sulle PR), riporta in corso i collegamenti archiviati che la contengono
  e la rilegge subito, così il cambio chiusa → aperta passa dalle regole.
- Controllato a fine giro, dopo aver pianificato le azioni: l'ultimo cambio
  di label su una PR appena mergiata produce comunque la sua azione.
- Una PR mai letta conta come non conclusa. I collegamenti in pausa non
  vengono archiviati in automatico (le loro PR non sono controllate, lo
  stato potrebbe essere vecchio).
- Archivia e Ripristina sono anche a mano. Un collegamento ripristinato
  non torna in archivio al giro dopo: ci torna solo quando una sua PR è
  stata di nuovo aperta e poi è di nuovo tutto concluso.

---

## 6. Milestone

| | Contenuto | Stato |
|---|---|---|
| M0 | Scheletro: impostazioni (token GitHub/Asana nel keyring, import da `gh`, workspace, cadenza), collegamento task ↔ PR con ricerca task, rilevamento PR collegate dalla descrizione, scheduler con ETag, diff label/stato → registro Attività | **fatto** |
| M1 | Progetti (repo + sub repo + progetto Asana), label scaricate da GitHub, regole per label compare/sparisce, azioni pianificate ed eseguite con ritentativi, modalità prova, archivio automatico, icona | **fatto** |
| M2 | Regole sui cambi di stato, PR collegate a mano o escluse, collegamenti modificabili, più progetti Asana per progetto, log con pulizia, task eliminato, notifiche desktop (1.0.0 → 1.1.0) | **fatto** |
| M3 | Creazione task Asana dall'app, scelta PR da "le mie PR aperte", campi custom non enum | |
| M4 | Tray, avvio automatico, build Windows/macOS via GitHub Actions | |

---

## 7. Domande aperte

1. Nella descrizione le PR collegate sono sempre URL / `owner/repo#n`, o
   anche `#123` dello stesso repo?
2. Le label che identificano le PR collegate: servono a *scoprirle* o
   solo a qualificarle?
3. Condizioni sul **gruppo** ("tutte le PR del collegamento hanno X")
   servono, o basta il singolo evento?
4. L'app deve restare attiva **in background** con la finestra chiusa
   (tray), e partire all'avvio del sistema?
5. **Piattaforme**: oltre a Linux servono davvero Windows/macOS?
