//! Los archivos y las carpetas que encuentra Canopy.
//!
//! Se recorre la carpeta personal cada vez que se abre, en un hilo de baja prioridad, y los nombres se quedan en
//! memoria: no se guarda ningún índice en el disco. Se busca en otro hilo, para que ni una carpeta enorme detenga
//! el escritorio. Mientras llega la respuesta a lo último que se ha escrito, vale la anterior.

use malus_de_common::canopy::{fold, likeness, FileKind};
use malus_de_common::config::CanopyConfig;
use std::cmp::Reverse;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tracing::warn;

/// Con esto sobra para cualquier carpeta personal; más allá, el índice pesaría demasiado.
const MAX_ENTRIES: usize = 300_000;
/// Al abrir y cerrar Canopy seguido no hace falta volver a mirar.
const FRESH: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    /// La carpeta en la que está, con `~` por la personal.
    pub folder: String,
    pub extension: String,
    pub is_dir: bool,
}

impl FileEntry {
    pub(crate) fn from_path(path: &Path, is_dir: bool) -> Option<Self> {
        let name = path.file_name()?.to_str()?.to_string();
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let folder = shown_folder(path.parent()?, &home);
        Some(Self { extension: extension(&name, is_dir), name, path: path.components().collect(), folder, is_dir })
    }
}

fn shown_folder(folder: &Path, home: &Path) -> String {
    match folder.strip_prefix(home) {
        Ok(inside) if inside.as_os_str().is_empty() => "~".to_string(),
        Ok(inside) => format!("~/{}", inside.display()),
        Err(_) => folder.display().to_string(),
    }
}

/// Qué se busca. Con el texto vacío, lo último que se ha cambiado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Question {
    pub query: String,
    /// Botón de categoría de los archivos: `0` es todo.
    pub chip: usize,
    pub limit: usize,
}

enum Request {
    Scan(Box<CanopyConfig>),
    Scanned(Index),
    Ask(u64, Question),
}

struct Answer {
    turn: u64,
    /// La carpeta personal ya se ha mirado alguna vez.
    ready: bool,
    found: Vec<FileEntry>,
}

pub(crate) struct CanopyFiles {
    requests: Sender<Request>,
    answers: Receiver<Answer>,
    asked: Option<Question>,
    /// Número de la última pregunta: las respuestas a otras ya no interesan.
    turn: u64,
    /// Lo que se ve no es todavía la respuesta a la última pregunta.
    pending: bool,
    pub found: Vec<FileEntry>,
    version: u64,
}

impl CanopyFiles {
    pub(crate) fn new() -> Self {
        let (requests, inbox) = channel();
        let (outbox, answers) = channel();
        let back = requests.clone();
        let spawned = std::thread::Builder::new()
            .name("malus-canopy-files".to_string())
            .spawn(move || serve(&inbox, &outbox, &back));
        if let Err(err) = spawned {
            warn!("⚠️ [Canopy] No se pudo iniciar el hilo de archivos: {err}");
        }
        Self { requests, answers, asked: None, turn: 0, pending: false, found: Vec::new(), version: 0 }
    }

    /// Cambia cada vez que llega algo que se ve.
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    pub(crate) fn pending(&self) -> bool {
        self.pending
    }

    /// Vuelve a mirar qué hay, con lo que ahora diga la configuración.
    pub(crate) fn scan(&self, config: &CanopyConfig) {
        let _ = self.requests.send(Request::Scan(Box::new(config.clone())));
    }

    /// Pide la respuesta a `question`, si no se ha pedido ya. `None`: no hay nada que buscar.
    pub(crate) fn ask(&mut self, question: Option<Question>) {
        if self.asked == question {
            return;
        }
        self.turn += 1;
        self.version += 1;
        self.pending = question.is_some();
        match &question {
            Some(question) => {
                // Lo que ya no se parece a lo escrito no puede quedarse, ni un momento, como resultado.
                let query = fold(question.query.trim());
                let same_chip = self.asked.as_ref().is_some_and(|asked| asked.chip == question.chip);
                self.found.retain(|file| {
                    same_chip && !query.is_empty() && closeness(&fold(&file.name), &fold(&file.folder), &query).is_some()
                });
                let _ = self.requests.send(Request::Ask(self.turn, question.clone()));
            }
            None => self.found.clear(),
        }
        self.asked = question;
    }

    /// Recoge lo que haya llegado, sin esperar. `true` si cambia lo que se ve.
    pub(crate) fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(answer) = self.answers.try_recv() {
            if answer.turn != self.turn || self.asked.is_none() {
                continue;
            }
            changed |= self.pending == answer.ready || answer.found != self.found;
            self.pending = !answer.ready;
            self.found = answer.found;
        }
        self.version += u64::from(changed);
        changed
    }
}

/// Termina al soltar [`CanopyFiles`], que cierra las respuestas. `back` mantiene abierta la entrada: por eso se
/// comprueba al enviar y, sin nada que enviar, al recibir el siguiente recorrido.
fn serve(inbox: &Receiver<Request>, outbox: &Sender<Answer>, back: &Sender<Request>) {
    let mut index = Index::default();
    let mut config = CanopyConfig::default();
    let mut asked: Option<(u64, Question)> = None;
    let mut scanning = false;
    let mut scanned_at: Option<Instant> = None;
    while let Ok(request) = inbox.recv() {
        let mut answer = false;
        // De varias preguntas seguidas solo interesa la última.
        for request in std::iter::once(request).chain(inbox.try_iter()) {
            match request {
                Request::Ask(turn, question) => {
                    asked = Some((turn, question));
                    answer = true;
                }
                Request::Scanned(new) => {
                    index = new;
                    scanning = false;
                    scanned_at = Some(Instant::now());
                    answer = true;
                }
                Request::Scan(new) => {
                    let same = config.excluded_folders == new.excluded_folders;
                    answer |= *new != config;
                    config = *new;
                    if scanning || same && scanned_at.is_some_and(|at| at.elapsed() < FRESH) {
                        continue;
                    }
                    let (config, back) = (config.clone(), back.clone());
                    let walk = move || {
                        // Solo este hilo: en Linux la prioridad es de cada uno.
                        let _ = rustix::process::setpriority_process(None, 15);
                        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
                        let _ = back.send(Request::Scanned(Index::scan(&home, &config)));
                    };
                    scanning = std::thread::Builder::new().name("malus-canopy-scan".to_string()).spawn(walk).is_ok();
                }
            }
        }
        if let Some((turn, question)) = asked.as_ref().filter(|_| answer) {
            let found = index.answer(question, &config);
            if outbox.send(Answer { turn: *turn, ready: scanned_at.is_some(), found }).is_err() {
                return;
            }
        }
    }
}

struct Entry {
    name: Box<str>,
    folded: Box<str>,
    folder: u32,
    is_dir: bool,
    modified: u64,
}

struct Folder {
    path: PathBuf,
    folded: Box<str>,
}

#[derive(Default)]
struct Index {
    home: PathBuf,
    folders: Vec<Folder>,
    entries: Vec<Entry>,
}

impl Index {
    /// Recorre `home` sin lo oculto, lo que se puede volver a generar ni lo que está en otro equipo.
    fn scan(home: &Path, config: &CanopyConfig) -> Self {
        let mut index = Self { home: home.to_path_buf(), ..Self::default() };
        let remote = remote_mounts();
        let mut pending = VecDeque::from([home.to_path_buf()]);
        // De lo de más arriba a lo más hondo: si no cabe todo, queda fuera lo que menos se busca.
        while let Some(folder) = pending.pop_front() {
            let Ok(entries) = std::fs::read_dir(&folder) else { continue };
            // Lo marca así quien lo genera: `target` de Cargo, cachés de Python…
            if folder.join("CACHEDIR.TAG").exists() {
                continue;
            }
            let at = index.folders.len() as u32;
            let folded = folder.strip_prefix(home).map_or_else(|_| folder.to_string_lossy(), Path::to_string_lossy);
            index.folders.push(Folder { folded: fold(&folded).into(), path: folder.clone() });
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) else { continue };
                let Ok(mut kind) = entry.file_type() else { continue };
                let path = entry.path();
                if kind.is_symlink() {
                    // Solo las carpetas que se han llevado a otro disco, como `~/Documentos`.
                    let elsewhere = folder == home && path.canonicalize().is_ok_and(|real| real.is_dir() && !real.starts_with(home));
                    let Some(target) = elsewhere.then(|| std::fs::metadata(&path).ok()).flatten() else { continue };
                    kind = target.file_type();
                }
                if !kind.is_dir() && !kind.is_file() || config.is_excluded(&path) {
                    continue;
                }
                if index.entries.len() >= MAX_ENTRIES {
                    warn!("[Canopy] Hay más de {MAX_ENTRIES} archivos: el resto no saldrá en la búsqueda");
                    return index;
                }
                let modified = entry.metadata().ok().and_then(|meta| meta.modified().ok());
                index.entries.push(Entry {
                    name: name.into(),
                    folded: fold(name).into(),
                    folder: at,
                    is_dir: kind.is_dir(),
                    modified: modified.and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map_or(0, |since| since.as_secs()),
                });
                if kind.is_dir() && !matches!(name, "node_modules" | "__pycache__") && !remote.contains(&path) {
                    pending.push_back(path);
                }
            }
        }
        index
    }

    fn answer(&self, question: &Question, config: &CanopyConfig) -> Vec<FileEntry> {
        let query = fold(question.query.trim());
        let mut best: Vec<(u32, bool, Reverse<u64>, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(at, entry)| {
                let extension = extension(&entry.name, entry.is_dir);
                if !config.shows(entry.is_dir, &extension) {
                    return None;
                }
                let kind = FileKind::of(&extension);
                let in_chip = match question.chip {
                    1 => kind == FileKind::Pdf,
                    2 => kind == FileKind::Images,
                    3 => matches!(
                        kind,
                        FileKind::Pdf | FileKind::Documents | FileKind::Spreadsheets | FileKind::Presentations
                    ),
                    4 => kind == FileKind::Developer,
                    _ => true,
                };
                if !in_chip || question.chip > 0 && entry.is_dir {
                    return None;
                }
                let folder = &self.folders[entry.folder as usize];
                let rank = if query.is_empty() {
                    // Un proyecto cambia cientos de archivos a la vez: aquí taparían todo lo demás.
                    let noise = entry.is_dir && config.show_files || kind == FileKind::Developer && question.chip == 0;
                    (!noise).then_some(0)?
                } else {
                    closeness(&entry.folded, &folder.folded, &query)?
                };
                // Fuera desde ya, aunque el índice sea de antes de quitarla.
                (config.excluded_folders.is_empty() || !config.is_excluded(&folder.path.join(&*entry.name)))
                    .then_some((rank, !entry.is_dir && !query.is_empty(), Reverse(entry.modified), at))
            })
            .collect();
        if best.len() > question.limit && question.limit > 0 {
            best.select_nth_unstable(question.limit - 1);
            best.truncate(question.limit);
        }
        best.sort_unstable();
        best.into_iter().map(|(.., at)| self.entry(&self.entries[at])).collect()
    }

    fn entry(&self, entry: &Entry) -> FileEntry {
        let folder = &self.folders[entry.folder as usize].path;
        FileEntry {
            name: entry.name.to_string(),
            path: folder.join(&*entry.name),
            folder: shown_folder(folder, &self.home),
            extension: extension(&entry.name, entry.is_dir),
            is_dir: entry.is_dir,
        }
    }
}

/// En minúsculas; vacía en las carpetas.
fn extension(name: &str, is_dir: bool) -> String {
    let extension = name.rsplit_once('.').filter(|_| !is_dir);
    extension.map_or_else(String::new, |(_, extension)| extension.to_lowercase())
}

/// Como [`likeness`], pero «facturas junio» también encuentra `Facturas/junio.pdf`: alguna palabra está en el
/// nombre y las demás, en su carpeta. Todo pasado ya por [`fold`].
fn closeness(name: &str, folder: &str, query: &str) -> Option<u32> {
    if let Some(near) = likeness(name, query) {
        return Some(near);
    }
    let mut words = query.split_whitespace();
    let in_name = words.clone().any(|word| name.contains(word));
    (in_name && words.all(|word| name.contains(word) || folder.contains(word))).then_some(6)
}

/// Dónde están montadas las carpetas de otros equipos: leerlas puede tardar, o no acabar nunca.
fn remote_mounts() -> HashSet<PathBuf> {
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    mounts.lines().filter_map(remote_mount).collect()
}

fn remote_mount(line: &str) -> Option<PathBuf> {
    let mut parts = line.split(' ').skip(1);
    let (path, kind) = (parts.next()?, parts.next()?);
    let remote = kind.starts_with("fuse")
        || kind.starts_with("nfs")
        || matches!(kind, "cifs" | "smb3" | "9p" | "ceph" | "afs" | "davfs" | "autofs");
    remote.then(|| PathBuf::from(path.replace("\\040", " ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("malus-canopy-files-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for (file, age) in [
                ("Documentos/Facturas/Junio 2026.pdf", 50),
                ("Documentos/Facturas/julio.pdf", 40),
                ("Documentos/Informe.odt", 30),
                ("Imágenes/Gráfico.png", 20),
                ("Proyectos/web/informe.rs", 1),
                ("Proyectos/web/node_modules/informe/informe.js", 1),
                ("Proyectos/web/target/informe.txt", 1),
                ("Proyectos/web/target/CACHEDIR.TAG", 1),
                (".oculto/informe.txt", 1),
                ("Privado/informe.txt", 10),
            ] {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                let written = std::fs::File::create(&path).unwrap();
                written.set_modified(UNIX_EPOCH + Duration::from_secs(1_800_000_000 - age * 60)).unwrap();
            }
            Self(root)
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names(index: &Index, config: &CanopyConfig, query: &str, chip: usize) -> Vec<String> {
        let question = Question { query: query.into(), chip, limit: 20 };
        index.answer(&question, config).into_iter().map(|file| format!("{}/{}", file.folder, file.name)).collect()
    }

    #[test]
    fn the_whole_home_is_searched_except_what_nobody_looks_for() {
        let home = Home::new("todo");
        let config = CanopyConfig::default();
        let index = Index::scan(&home.0, &config);
        assert_eq!(
            names(&index, &config, "INFORME", 0),
            ["~/Proyectos/web/informe.rs", "~/Privado/informe.txt", "~/Documentos/Informe.odt"]
        );
        assert_eq!(names(&index, &config, "grafico", 0), ["~/Imágenes/Gráfico.png"]);
        assert_eq!(names(&index, &config, "factura", 0), ["~/Documentos/Facturas"], "las carpetas también");
        assert_eq!(names(&index, &config, "facturas junio", 0), ["~/Documentos/Facturas/Junio 2026.pdf"]);
        assert_eq!(names(&index, &config, "informe", 4), ["~/Proyectos/web/informe.rs"]);
        // Sin escribir nada, lo último que se ha cambiado, sin el código.
        assert_eq!(names(&index, &config, "", 0)[..2], ["~/Privado/informe.txt", "~/Imágenes/Gráfico.png"]);
    }

    #[test]
    fn what_settings_hide_does_not_come_out() {
        let home = Home::new("oculto");
        let config = CanopyConfig::default();
        let index = Index::scan(&home.0, &config);
        let hidden = CanopyConfig {
            hidden_kinds: vec![FileKind::Developer],
            hidden_extensions: vec!["odt".into()],
            excluded_folders: vec![home.0.join("Privado")],
            show_folders: false,
            ..config
        };
        assert!(names(&index, &hidden, "informe", 0).is_empty(), "también con el índice de antes");
        assert!(names(&index, &hidden, "facturas", 0).is_empty());
        let index = Index::scan(&home.0, &hidden);
        assert!(index.entries.iter().all(|entry| &*entry.name != "Privado"));
        let folders = CanopyConfig { show_files: false, ..CanopyConfig::default() };
        assert_eq!(names(&index, &folders, "facturas", 0), ["~/Documentos/Facturas"]);
        assert!(names(&index, &folders, "julio", 0).is_empty());
    }

    #[test]
    fn answers_come_later_and_only_the_last_one_counts() {
        let mut files = CanopyFiles::new();
        let entry = |name: &str| FileEntry {
            name: name.into(),
            path: name.into(),
            folder: "~".into(),
            extension: "txt".into(),
            is_dir: false,
        };
        files.found = vec![entry("informe.txt"), entry("infusión.txt")];
        let question = |query: &str| Some(Question { query: query.into(), chip: 0, limit: 5 });
        files.asked = question("inf");
        files.ask(question("infor"));
        assert_eq!(files.found.len(), 1, "lo anterior que aún vale se queda");
        files.ask(question("informe"));
        // Sin carpeta que mirar, el índice queda vacío pero ya contesta.
        files.scan(&CanopyConfig { excluded_folders: vec!["/".into()], ..CanopyConfig::default() });
        let limit = Instant::now() + Duration::from_secs(10);
        while files.pending() {
            files.poll();
            assert!(Instant::now() < limit, "no contestó");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(files.found.is_empty());
        files.found = vec![entry("informe.txt")];
        files.ask(None);
        assert!(files.found.is_empty());
    }

    #[test]
    fn folders_of_other_computers_are_not_read() {
        assert_eq!(
            remote_mount("host:/x /home/a/Mi\\040nube fuse.sshfs rw 0 0"),
            Some(PathBuf::from("/home/a/Mi nube"))
        );
        assert_eq!(remote_mount("/dev/sda1 /home/a/Datos ext4 rw 0 0"), None);
    }
}
