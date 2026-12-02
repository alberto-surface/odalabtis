# Odalabtis

App desktop locale che **collega task Asana a pull request GitHub** e tiene
aggiornati i task quando le PR cambiano. A una cadenza configurabile controlla
label e stato delle PR seguite e, secondo regole definite per progetto,
commenta il task Asana, ne cambia un campo, lo sposta di sezione o lo completa.

Tauri 2 + React + Rust, dati in SQLite in locale. Nessun server: i token
restano nel portachiavi di sistema e le chiamate a GitHub e Asana partono dalla
macchina.

Versione **1.1.0**. Decisioni di progetto e modello dati in
[PROPOSTA.md](PROPOSTA.md).

---

## Installazione

```bash
sudo apt install ./Odalabtis_1.1.0_amd64.deb
```

Il pacchetto si genera con `npm run tauri build -- --bundles deb` e finisce in
`src-tauri/target/release/bundle/deb/`.

## Configurazione (Impostazioni)

### GitHub

- **"Usa il token della GitHub CLI (gh)"** se `gh` è già autenticato:
  è il modo più rapido.
- Oppure incolla un token:
  - **fine-grained**: *Pull requests: read* e *Metadata: read* sui repo da
    seguire, più *Pull requests: write* se vuoi riaprire le PR chiuse
    dall'app;
  - **classic**: scope `repo`.

### Asana

Personal Access Token (Asana → Impostazioni → App → Console sviluppatori),
poi scegli il workspace.

I token vanno nel portachiavi di sistema. Se il portachiavi non è
disponibile finiscono nel database dell'app, e Impostazioni lo segnala.

### Progetti

Un progetto raggruppa i repo che seguono le stesse regole:

- **repo principale** e **sub repo**. "Rileva submodule" li legge da
  `.gitmodules`. Un repo può stare in un solo progetto;
- **progetti Asana** in cui possono stare i task. Ogni collegamento ne sceglie
  uno.

Al salvataggio vengono scaricate le label di tutti i repo.

### Regole

Per ogni progetto ci sono due tabelle.

**Stati della PR**: cosa fare quando una PR entra in *bozza*, *aperta*
(pronta per la review o riaperta), *chiusa* (senza merge) o *mergiata*. Ogni
stato ha anche il flag **Archivia**, spiegato sotto.

**Label**: cosa fare quando una label **compare** su una PR o ne
**sparisce**.

Azioni disponibili:

| Azione | Note |
|---|---|
| Nessuna azione | default |
| Commento | testo con variabili, vedi sotto |
| Imposta campo | campi custom a tendina dei progetti Asana del progetto |
| Sposta in sezione | una sezione per progetto Asana, oppure «non spostare»; si usa quella del progetto Asana del collegamento |
| Completa / Riapri task | |

Variabili dei commenti: `{label}` `{pr}` `{pr_title}` `{pr_url}` `{repo}`
`{author}` `{stato}` `{stato_precedente}`.

### Controllo periodico

- **Cadenza**: da 1 minuto a 24 ore.
- **Modalità prova**: attiva di default. Le azioni compaiono in Attività
  ma non vengono eseguite su Asana.
- **Conservazione** di log e attività: N giorni, default 30.
- **Notifiche desktop**: attive di default. Una notifica per controllo, solo
  se ha trovato cambiamenti, con una riga per task e PR (al massimo 5).
  «Prova notifica» verifica che il sistema le mostri.

## Uso

**Collegamenti**: scegli il task Asana (ricerca o link), incolla la PR
(URL o `owner/repo#123`) e scegli il progetto Asana del task.

- **PR collegate**: le PR citate nella descrizione della PR principale
  vengono seguite anche loro. Da **Modifica** puoi cambiare task o progetto
  Asana, aggiungere PR collegate a mano o toglierne. Una PR citata nella
  descrizione e tolta a mano resta *esclusa*.
- **Archivio**: un collegamento va in archivio quando **tutte** le sue PR
  sono in uno stato con *Archivia* (di default mergiata e chiusa). Da quel
  momento non viene più controllato; **Ripristina** lo riporta in corso.
- **Riapri**: compare sulle PR chiuse (non mergiate). Riapre la PR su
  GitHub e riporta in corso i collegamenti archiviati che la contengono.
- **Attività**: ogni cambiamento rilevato (label, stato, PR collegate) e
  l'azione Asana che ha prodotto, con il suo stato: *prova*, *in attesa*,
  *eseguita*, *fallita*. Le azioni che falliscono vengono ritentate fino a 5
  volte.
- **Task eliminato su Asana**: quando un'azione fallisce con 404/400, l'app
  chiede ad Asana se il task esiste ancora. Solo se Asana stessa risponde che
  non esiste, il collegamento viene segnato e le sue azioni vengono
  registrate come fallite senza essere inviate. Un 404 che non viene da Asana,
  per esempio da un proxy, e gli errori di rete restano errori normali e
  vengono ritentati. Dalla scheda: «Modifica» per scegliere un altro task
  oppure «Verifica di nuovo» se l'hai ripristinato dal cestino di Asana.
- **Log**: errori GitHub e Asana, azioni eseguite, archiviazioni, modifiche
  a collegamenti, progetti e impostazioni.

La prima lettura di una PR fissa la situazione di partenza e non genera
azioni.

## Dati

| | Percorso (Linux) |
|---|---|
| Database | `~/.local/share/com.odalabtis.app/odalabtis.db` |
| Token | portachiavi di sistema, servizio `odalabtis` |

Ripartire da zero: chiudi l'app, cancella `odalabtis.db*`. I token restano
nel portachiavi; per toglierli:

```bash
secret-tool clear service odalabtis username github-token
secret-tool clear service odalabtis username asana-pat
```

## Limiti noti

- Il controllo gira **solo con l'app aperta**: non c'è icona nell'area di
  notifica né avvio automatico. Al riavvio i cambiamenti avvenuti nel frattempo
  vengono comunque rilevati, come differenza rispetto all'ultima lettura.
- **Imposta campo** gestisce solo i campi a tendina (enum).
- **Sposta in sezione** funziona solo se il task sta davvero nel progetto
  Asana scelto sul collegamento.
- Gli archiviati non vengono più controllati: una PR chiusa riaperta da
  GitHub dopo l'archiviazione non viene vista (usa **Ripristina** o
  **Riapri** dall'app).
- `#123` da solo nella descrizione non viene riconosciuto come PR collegata:
  servono l'URL o `owner/repo#123`.
- Pacchetti solo per Linux (`.deb`). Per Windows e macOS serve compilare su
  quelle piattaforme.

## Sviluppo

```bash
npm install
npm run tauri dev                       # app di sviluppo
npm test                                # test Rust (cargo test)
npm run build                           # tsc + vite
npm run tauri build -- --bundles deb    # pacchetto .deb
```

Struttura e convenzioni in [CLAUDE.md](CLAUDE.md). La versione va cambiata in
`package.json`, `src-tauri/Cargo.toml` e `src-tauri/tauri.conf.json`.
