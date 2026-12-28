//! 폴더 용량 스캔. 디렉터리 목록만 읽고 파일 내용은 읽지 않는다.

use std::{
    collections::HashSet,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetCompressedFileSizeW, GetFileInformationByHandle,
        },
    },
    core::PCWSTR,
};

pub const ROOT: u32 = 0;
/// 이보다 작은 파일은 따로 기억하지 않고 폴더별 합계만 남긴다.
const BIG_FILE: u64 = 64 << 20;

pub const KINDS: [&str; 8] =
    ["영상", "이미지", "소리", "압축·디스크", "문서", "프로그램", "AI 모델", "기타"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Dir,
    File,
    /// 폴더 바로 아래에 있는 작은 파일들의 합
    Small,
}

struct Node {
    parent: u32,
    name: Box<str>,
    dir: bool,
    /// 파일은 크기, 폴더는 아래 전체의 합
    size: u64,
    files: u64,
    small: u64,
    small_files: u64,
    children: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// Small이면 부모 폴더의 번호
    pub id: u32,
    pub kind: Kind,
    pub name: String,
    pub size: u64,
    pub files: u64,
}

#[derive(Clone, Default)]
pub struct Stats {
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    /// 권한 등으로 읽지 못한 폴더
    pub denied: u64,
    /// 내용이 클라우드에만 있어 크기에서 뺀 항목
    pub cloud: u64,
    pub kinds: [u64; KINDS.len()],
    pub elapsed: Duration,
    pub done: bool,
}

struct Inner {
    nodes: Vec<Node>,
    big: Vec<u32>,
    /// 이름이 여럿인 큰 파일의 (볼륨, 파일 번호). 두 번째 이름부터는 세지 않는다.
    linked: HashSet<(u32, u64)>,
    jobs: Vec<(u32, PathBuf)>,
    running: usize,
    stats: Stats,
}

pub struct Scan {
    pub label: String,
    inner: Mutex<Inner>,
    wake: Condvar,
    cancel: AtomicBool,
    started: Instant,
}

/// 폴더 하나를 읽은 결과. 잠금 밖에서 만든다.
#[derive(Default)]
struct Listing {
    dirs: Vec<(Box<str>, PathBuf)>,
    big: Vec<Big>,
    small: u64,
    small_files: u64,
    denied: u64,
    cloud: u64,
    kinds: [u64; KINDS.len()],
}

struct Big {
    name: Box<str>,
    size: u64,
    kind: usize,
    /// 하드 링크가 여럿일 때만
    link: Option<(u32, u64)>,
}

impl Scan {
    pub fn start(label: String, root: PathBuf) -> Arc<Self> {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
        let node = Node {
            parent: ROOT,
            name: label.as_str().into(),
            dir: true,
            size: 0,
            files: 0,
            small: 0,
            small_files: 0,
            children: Vec::new(),
        };
        let scan = Arc::new(Self {
            label,
            inner: Mutex::new(Inner {
                nodes: vec![node],
                big: Vec::new(),
                linked: HashSet::new(),
                jobs: vec![(ROOT, root)],
                running: 0,
                stats: Stats { dirs: 1, ..Stats::default() },
            }),
            wake: Condvar::new(),
            cancel: AtomicBool::new(false),
            started: Instant::now(),
        });
        for _ in 0..threads {
            let scan = Arc::clone(&scan);
            std::thread::spawn(move || scan.work());
        }
        scan
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.wake.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self) {
        let mut inner = self.lock();
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return;
            }
            let Some((id, path)) = inner.jobs.pop() else {
                if inner.running == 0 {
                    if !inner.stats.done {
                        inner.stats.done = true;
                        inner.stats.elapsed = self.started.elapsed();
                    }
                    self.wake.notify_all();
                    return;
                }
                inner = self.wake.wait(inner).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            inner.running += 1;
            drop(inner);
            let listing = read(&path, &self.cancel);
            inner = self.lock();
            inner.running -= 1;
            inner.add(id, listing);
            self.wake.notify_all();
        }
    }

    pub fn stats(&self) -> Stats {
        let mut stats = self.lock().stats.clone();
        if !stats.done {
            stats.elapsed = self.started.elapsed();
        }
        stats
    }

    /// 폴더 바로 아래 항목을 큰 것부터.
    pub fn entries(&self, dir: u32) -> Vec<Entry> {
        let inner = self.lock();
        let node = &inner.nodes[dir as usize];
        let mut out: Vec<Entry> = node
            .children
            .iter()
            .map(|&id| {
                let n = &inner.nodes[id as usize];
                Entry {
                    id,
                    kind: if n.dir { Kind::Dir } else { Kind::File },
                    name: n.name.to_string(),
                    size: n.size,
                    files: n.files,
                }
            })
            .collect();
        if node.small_files > 0 {
            out.push(Entry {
                id: dir,
                kind: Kind::Small,
                name: "작은 파일들".into(),
                size: node.small,
                files: node.small_files,
            });
        }
        drop(inner);
        out.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// 폴더 아래 전체에서 가장 큰 파일들.
    pub fn biggest(&self, dir: u32, count: usize) -> Vec<(String, u64)> {
        let inner = self.lock();
        let mut ids: Vec<u32> = inner.big.iter().copied().filter(|&id| inner.within(id, dir)).collect();
        ids.sort_by_key(|&id| std::cmp::Reverse(inner.nodes[id as usize].size));
        ids.truncate(count);
        ids.iter()
            .map(|&id| {
                let n = &inner.nodes[id as usize];
                (n.name.to_string(), n.size)
            })
            .collect()
    }

    pub fn parent(&self, id: u32) -> u32 {
        self.lock().nodes[id as usize].parent
    }

    /// 루트부터 이어진 이름과 그 폴더의 크기.
    pub fn path(&self, id: u32) -> (Vec<String>, u64) {
        let inner = self.lock();
        let mut names = vec![inner.nodes[id as usize].name.to_string()];
        let mut at = id;
        while at != ROOT {
            at = inner.nodes[at as usize].parent;
            names.push(inner.nodes[at as usize].name.to_string());
        }
        names.reverse();
        (names, inner.nodes[id as usize].size)
    }
}

impl Inner {
    fn within(&self, mut id: u32, dir: u32) -> bool {
        while id != ROOT {
            if id == dir {
                return true;
            }
            id = self.nodes[id as usize].parent;
        }
        dir == ROOT
    }

    fn push(&mut self, parent: u32, name: Box<str>, dir: bool, size: u64) -> u32 {
        let id = u32::try_from(self.nodes.len()).expect("폴더가 42억 개를 넘을 수 없다");
        self.nodes.push(Node {
            parent,
            name,
            dir,
            size,
            files: u64::from(!dir),
            small: 0,
            small_files: 0,
            children: Vec::new(),
        });
        self.nodes[parent as usize].children.push(id);
        id
    }

    fn add(&mut self, id: u32, mut l: Listing) {
        l.big.retain(|f| f.link.is_none_or(|key| self.linked.insert(key)));
        for f in &l.big {
            l.kinds[f.kind] += f.size;
        }
        let bytes = l.small + l.big.iter().map(|f| f.size).sum::<u64>();
        let files = l.small_files + l.big.len() as u64;
        self.stats.bytes += bytes;
        self.stats.files += files;
        self.stats.dirs += l.dirs.len() as u64;
        self.stats.denied += l.denied;
        self.stats.cloud += l.cloud;
        for (sum, n) in self.stats.kinds.iter_mut().zip(l.kinds) {
            *sum += n;
        }
        self.nodes[id as usize].small = l.small;
        self.nodes[id as usize].small_files = l.small_files;
        for f in l.big {
            let file = self.push(id, f.name, false, f.size);
            self.big.push(file);
        }
        for (name, path) in l.dirs {
            let dir = self.push(id, name, true, 0);
            self.jobs.push((dir, path));
        }
        let mut at = id;
        loop {
            let node = &mut self.nodes[at as usize];
            node.size += bytes;
            node.files += files;
            if at == ROOT {
                break;
            }
            at = node.parent;
        }
    }
}

fn read(path: &Path, cancel: &AtomicBool) -> Listing {
    // 목록을 읽는 것만으로 내려받기가 시작될 수 있는 폴더와, 내용이 이 PC에 없는 파일
    const RECALL_ON_OPEN: u32 = 0x0004_0000;
    const NOT_LOCAL: u32 = 0x0040_0000 | RECALL_ON_OPEN | 0x1000;
    // 스파스 파일과 NTFS 압축 파일은 보이는 크기보다 적게 차지한다.
    const SHRUNK: u32 = 0x200 | 0x800;
    let mut out = Listing::default();
    let Ok(entries) = std::fs::read_dir(path) else {
        out.denied = 1;
        return out;
    };
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // 윈도우에서는 목록에 크기와 속성이 함께 와서 추가 조회가 없다.
        let Ok((entry, meta)) = entry.and_then(|e| e.metadata().map(|m| (e, m))) else {
            out.denied += 1;
            break;
        };
        // 심볼릭 링크와 정션은 다른 곳을 가리키므로 두 번 세지 않게 건너뛴다.
        if meta.file_type().is_symlink() {
            continue;
        }
        let attributes = meta.file_attributes();
        let name = entry.file_name().to_string_lossy().into_owned();
        if meta.is_dir() {
            if attributes & RECALL_ON_OPEN != 0 {
                out.cloud += 1;
            } else {
                out.dirs.push((name.into(), entry.path()));
            }
            continue;
        }
        if attributes & NOT_LOCAL != 0 {
            out.cloud += 1;
            continue;
        }
        let size = meta.len();
        let kind = kind_of(&name);
        if size >= BIG_FILE {
            let path = entry.path();
            let size = if attributes & SHRUNK != 0 { on_disk(&path).unwrap_or(size) } else { size };
            out.big.push(Big { name: name.into(), size, kind, link: link_key(&path) });
        } else {
            out.kinds[kind] += size;
            out.small += size;
            out.small_files += 1;
        }
    }
    out
}

/// 디스크에서 실제로 차지하는 크기.
fn on_disk(path: &Path) -> Option<u64> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut high = 0;
    // SAFETY: wide는 널로 끝나고 high는 지역 변수다.
    let low = unsafe { GetCompressedFileSizeW(PCWSTR(wide.as_ptr()), Some(&mut high)) };
    (low != u32::MAX).then_some(u64::from(high) << 32 | u64::from(low))
}

/// 이름이 여럿인 파일이면 (볼륨, 파일 번호).
fn link_key(path: &Path) -> Option<(u32, u64)> {
    // 권한 0은 속성만 묻는 열기라 내용을 읽지 않고 다른 프로그램도 막지 않는다.
    let file = std::fs::OpenOptions::new().access_mode(0).share_mode(7).open(path).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file이 살아 있는 동안만 핸들을 쓰고 info는 지역 변수다.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    let index = u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow);
    (info.nNumberOfLinks > 1).then_some((info.dwVolumeSerialNumber, index))
}

/// KINDS의 번호.
fn kind_of(name: &str) -> usize {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "m4v" | "flv" | "m2ts" | "mpg" | "mpeg" => 0,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "avif" | "psd"
        | "raw" | "cr2" | "nef" | "arw" | "dng" | "exr" => 1,
        "mp3" | "flac" | "wav" | "m4a" | "aac" | "ogg" | "opus" | "wma" => 2,
        "zip" | "7z" | "rar" | "gz" | "xz" | "zst" | "tar" | "bz2" | "iso" | "vhd" | "vhdx"
        | "vmdk" | "vdi" | "qcow2" | "img" | "wim" | "esd" | "cab" => 3,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "hwp" | "hwpx" | "txt" | "md"
        | "epub" | "csv" => 4,
        "exe" | "dll" | "sys" | "msi" | "msix" | "lib" | "pdb" | "so" | "rlib" | "node" | "pyd" => 5,
        "safetensors" | "gguf" | "ckpt" | "pt" | "pth" | "onnx" => 6,
        _ => 7,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::fs;

    pub fn finish(scan: &Scan) {
        let limit = Instant::now() + Duration::from_secs(60);
        while !scan.stats().done {
            assert!(Instant::now() < limit, "스캔이 끝나지 않음");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 시험이 끝나면 지워지는 임시 폴더. 이름은 시험마다 다르다.
    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("arba-diskmon-{}-{name}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sizes_add_up_through_the_tree() {
        let t = Temp::new("tree");
        fs::create_dir_all(t.0.join("a/b")).unwrap();
        fs::create_dir_all(t.0.join("빈 폴더")).unwrap();
        fs::write(t.0.join("a/one.txt"), vec![0; 1000]).unwrap();
        fs::write(t.0.join("a/b/two.mp4"), vec![0; 3000]).unwrap();
        fs::write(t.0.join("top.bin"), vec![0; 10]).unwrap();
        fs::File::create(t.0.join("a/b/big.iso")).unwrap().set_len(BIG_FILE).unwrap();

        let scan = Scan::start("T".into(), t.0.clone());
        finish(&scan);
        let s = scan.stats();
        assert_eq!((s.files, s.dirs, s.denied), (4, 4, 0));
        assert_eq!(s.bytes, BIG_FILE + 4010);
        assert_eq!((s.kinds[0], s.kinds[3], s.kinds[4]), (3000, BIG_FILE, 1000));

        let top = scan.entries(ROOT);
        let names: Vec<_> = top.iter().map(|e| (e.name.as_str(), e.size, e.kind)).collect();
        assert_eq!(
            names,
            [("a", BIG_FILE + 4000, Kind::Dir), ("작은 파일들", 10, Kind::Small), ("빈 폴더", 0, Kind::Dir)]
        );
        let a = top[0].id;
        let b = scan.entries(a)[0].id;
        assert_eq!(scan.path(b), (vec!["T".into(), "a".into(), "b".into()], BIG_FILE + 3000));
        assert_eq!(scan.parent(b), a);
        assert_eq!(scan.biggest(a, 5), [("big.iso".to_owned(), BIG_FILE)]);
        assert!(scan.biggest(top[2].id, 5).is_empty());
    }

    #[test]
    fn junctions_are_not_counted_twice() {
        let t = Temp::new("junction");
        fs::create_dir_all(t.0.join("real")).unwrap();
        fs::write(t.0.join("real/x"), vec![0; 500]).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(t.0.join("link"))
            .arg(t.0.join("real"))
            .output()
            .unwrap();
        assert!(made.status.success());
        let scan = Scan::start("T".into(), t.0.clone());
        finish(&scan);
        assert_eq!(scan.stats().bytes, 500);
        // 정션만 먼저 지워 원본을 건드리지 않게 한다.
        fs::remove_dir(t.0.join("link")).unwrap();
    }

    #[test]
    fn hard_links_and_sparse_files_count_once_at_their_real_size() {
        let t = Temp::new("links");
        fs::File::create(t.0.join("one.iso")).unwrap().set_len(BIG_FILE).unwrap();
        fs::hard_link(t.0.join("one.iso"), t.0.join("two.iso")).unwrap();
        let sparse = t.0.join("sparse.vhdx");
        fs::write(&sparse, b"").unwrap();
        let made = std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(&sparse).output();
        assert!(made.unwrap().status.success());
        fs::OpenOptions::new().write(true).open(&sparse).unwrap().set_len(BIG_FILE * 4).unwrap();
        let scan = Scan::start("T".into(), t.0.clone());
        finish(&scan);
        let s = scan.stats();
        assert_eq!((s.bytes, s.files, s.kinds[3]), (BIG_FILE, 2, BIG_FILE));
    }

    #[test]
    fn missing_folder_finishes_as_denied() {
        let scan = Scan::start("T".into(), std::env::temp_dir().join("arba-diskmon-없는-폴더"));
        finish(&scan);
        assert_eq!(scan.stats().denied, 1);
    }

    /// 실제 드라이브 전체. 느려서 따로 돌린다:
    /// `ARBA_DISKMON_ROOT='O:\' cargo test real_drive -- --ignored --nocapture`
    #[test]
    #[ignore = "드라이브 전체를 읽어 오래 걸림"]
    fn real_drive() {
        let root = std::env::var("ARBA_DISKMON_ROOT").expect("ARBA_DISKMON_ROOT");
        let scan = Scan::start(root.clone(), PathBuf::from(root));
        while !scan.stats().done {
            std::thread::sleep(Duration::from_millis(200));
        }
        let s = scan.stats();
        println!(
            "bytes {} files {} dirs {} denied {} cloud {} secs {:.1}",
            s.bytes, s.files, s.dirs, s.denied, s.cloud, s.elapsed.as_secs_f32()
        );
        assert_eq!(scan.entries(ROOT).iter().map(|e| e.size).sum::<u64>(), s.bytes);
    }

    #[test]
    fn kinds_by_extension() {
        for (name, kind) in [("A.MKV", "영상"), ("m.gguf", "AI 모델"), ("x.tar.gz", "압축·디스크"), ("Makefile", "기타")] {
            assert_eq!(KINDS[kind_of(name)], kind, "{name}");
        }
    }
}
