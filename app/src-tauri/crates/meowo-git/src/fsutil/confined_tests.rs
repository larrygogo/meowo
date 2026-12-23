use super::*;
use std::process::Command;

struct Place {
    base: tempfile::TempDir,
}

impl Place {
    /// main 是当前项目，tree 是它的 worktree，private 是项目外的目录。
    fn new() -> Self {
        let place = Self { base: tempfile::tempdir().unwrap() };
        for dir in ["main", "private"] {
            std::fs::create_dir(place.base.path().join(dir)).unwrap();
        }
        std::fs::write(place.at("private\\key.txt"), "TOPSECRET").unwrap();
        std::fs::write(place.at("main\\a.txt"), "one\ntwo\n").unwrap();
        place.git("main", &["init", "-q"]);
        place.git("main", &["add", "."]);
        place.git("main", &["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "x"]);
        place.git("main", &["worktree", "add", "-q", &place.at("tree")]);
        std::fs::write(place.at("tree\\b.txt"), "from worktree").unwrap();
        place
    }
    fn at(&self, path: &str) -> String {
        self.base.path().join(path).to_str().unwrap().into()
    }
    fn git(&self, dir: &str, args: &[&str]) {
        let out = Command::new("git").current_dir(self.at(dir)).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    fn junction(&self, link: &str, target: &str) {
        let out = Command::new("cmd").args(["/c", "mklink", "/J", &self.at(link), &self.at(target)]).output().unwrap();
        assert!(out.status.success());
    }
    fn denied(&self, path: &str) {
        let cwd = self.at("main");
        assert!(read(&cwd, path).is_err(), "read {path}");
        assert!(list(&cwd, path).is_err(), "list {path}");
        assert!(search(&cwd, path, "TOPSECRET").is_err(), "search {path}");
    }
}

#[test]
fn every_spelling_of_an_outside_path_is_refused() {
    let place = Place::new();
    let key = place.at("private\\key.txt");
    let drive = &key[..2];
    for path in [
        "../private/key.txt".into(), "..\\private".into(), "sub/../../private/key.txt".into(), key.clone(), place.at("private"),
        key.to_uppercase(), key.replace('\\', "/"), format!("\\\\?\\{key}"), format!("//?/{key}"), format!("\\\\.\\{key}"),
        format!("\\??\\{key}"), key[2..].into(), format!("{drive}key.txt"), place.at("tree\\..\\private\\key.txt"),
        "\\\\host\\share\\x".into(), "//host/share/x".into(), "/\\host/share/x".into(), format!("\\\\localhost\\{}$\\x", &drive[..1]),
        "a.txt:stream".into(), "a.txt::$DATA".into(), "NUL".into(), "CON".into(), "a.txt\0".into(),
    ] {
        place.denied(&path);
    }
}

#[test]
fn harmless_spellings_reach_the_same_file() {
    let place = Place::new();
    let cwd = place.at("main");
    let full = place.at("main\\a.txt");
    for path in ["a.txt", "./A.TXT", ".\\a.txt", &full, &full.to_uppercase(), &full.replace('\\', "/")] {
        assert_eq!(read(&cwd, path).unwrap().0, "one\ntwo\n", "{path}");
    }
    // 短文件名没开启的盘上查不到别名，跳过那一半。
    std::fs::write(place.at("main\\long file name.txt"), "long").unwrap();
    if let Ok((text, _)) = read(&cwd, "LONGFI~1.TXT") {
        assert_eq!(text, "long");
    }
    assert!(read(&cwd, "..\\PRIVAT~1\\key.txt").is_err());
}

#[test]
fn links_are_never_followed_even_inside_the_project() {
    let place = Place::new();
    place.junction("main\\out", "private");
    place.junction("tree\\out", "private");
    // 没有创建符号链接的权限时只测 junction。
    let _ = std::os::windows::fs::symlink_file(place.at("private\\key.txt"), place.at("main\\link.txt"));
    let _ = std::os::windows::fs::symlink_dir("\\\\host\\share", place.at("main\\net"));
    for path in ["out", "out/key.txt", "link.txt", "net", "net/x", &place.at("main\\out\\key.txt"), &place.at("tree\\out\\key.txt")] {
        place.denied(path);
    }
    let cwd = place.at("main");
    assert!(list(&cwd, "").unwrap().0.contains(&"out@".into()));
    for root in ["".into(), place.at("tree")] {
        assert!(search(&cwd, &root, "TOPSECRET").unwrap().lines.is_empty());
    }
}

#[test]
fn a_directory_swapped_for_a_link_after_opening_leads_nowhere() {
    let place = Place::new();
    std::fs::create_dir(place.at("main\\sub")).unwrap();
    std::fs::write(place.at("main\\sub\\key.txt"), "inside").unwrap();
    let root = trusted(&place.at("main")).unwrap();
    let sub = child(&root, "sub", 0).unwrap();
    // 检查过的目录在读取之前被换成了指向项目外的 junction。
    std::fs::rename(place.at("main\\sub"), place.at("main\\old")).unwrap();
    place.junction("main\\sub", "private");
    let file = child(&sub, "key.txt", FILE_GENERIC_READ & !SYNCHRONIZE).unwrap();
    assert_eq!(text(file, FILE_BYTES).unwrap().unwrap().0, "inside");
    assert!(child(&root, "sub", 0).is_none());
}

#[test]
fn swapping_a_link_in_and_out_never_leaks() {
    let place = Place::new();
    let cwd = place.at("main");
    std::fs::create_dir(place.at("main\\real")).unwrap();
    std::fs::write(place.at("main\\real\\key.txt"), "inside").unwrap();
    place.junction("main\\fake", "private");
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                for from in ["main\\real", "main\\fake"] {
                    let _ = std::fs::rename(place.at(from), place.at("main\\now"));
                    let _ = std::fs::rename(place.at("main\\now"), place.at(from));
                }
            }
        });
        let mut inside = 0;
        for _ in 0..3000 {
            if let Ok((text, _)) = read(&cwd, "now/key.txt") {
                assert_eq!(text, "inside");
                inside += 1;
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(inside > 0, "一次都没读到，测试没有起作用");
    });
}

#[test]
fn a_worktree_must_be_recognised_by_both_sides() {
    let place = Place::new();
    let cwd = place.at("main");
    assert_eq!(read(&cwd, &place.at("tree\\b.txt")).unwrap().0, "from worktree");
    assert_eq!(search(&cwd, &place.at("tree"), "from worktree").unwrap().lines.len(), 1);

    // 只改项目里的登记，说项目外的目录是 worktree。
    let admin = place.at("main\\.git\\worktrees\\fake");
    std::fs::create_dir(&admin).unwrap();
    std::fs::write(format!("{admin}\\gitdir"), place.at("private\\.git")).unwrap();
    std::fs::write(format!("{admin}\\commondir"), "../..").unwrap();
    place.denied(&place.at("private\\key.txt"));
    // 改写真 worktree 的登记，也不会带上别的目录，原来那个反而不再被承认。
    std::fs::write(place.at("main\\.git\\worktrees\\tree\\gitdir"), place.at("private\\.git")).unwrap();
    place.denied(&place.at("private\\key.txt"));
    place.denied(&place.at("tree\\b.txt"));
}

#[test]
fn other_repositories_and_their_worktrees_stay_closed() {
    let (place, other) = (Place::new(), Place::new());
    for path in ["main\\a.txt", "tree\\b.txt"] {
        place.denied(&other.at(path));
    }
    // 把当前项目改成指向别人的仓库，对方没有登记这个目录。
    let cwd = place.at("private");
    std::fs::write(place.at("private\\.git"), format!("gitdir: {}", other.at("main\\.git\\worktrees\\tree"))).unwrap();
    assert!(read(&cwd, &other.at("tree\\b.txt")).is_err());
    assert!(read(&cwd, &other.at("main\\a.txt")).is_err());
}

#[test]
fn worktrees_are_visible_from_a_sibling_a_subdirectory_and_a_parent_folder() {
    let place = Place::new();
    place.git("main", &["worktree", "add", "-q", &place.at("second")]);
    let second = place.at("second\\a.txt");
    assert!(read(&place.at("tree"), &second).is_ok());
    std::fs::create_dir(place.at("main\\sub")).unwrap();
    assert!(read(&place.at("main\\sub"), &second).is_ok());
    // 开在子目录时，上面的目录不因此放开。
    assert!(read(&place.at("main\\sub"), &place.at("main\\a.txt")).is_err());
    // 主目录下的子仓库，worktree 开在主目录外面。
    let outer = tempfile::tempdir().unwrap();
    let far = outer.path().join("far");
    place.git("main", &["worktree", "add", "-q", far.to_str().unwrap()]);
    assert!(read(&place.at(""), far.join("a.txt").to_str().unwrap()).is_ok());
    assert!(read(&place.at("private"), far.join("a.txt").to_str().unwrap()).is_err());
}

#[test]
fn relative_worktree_links_are_understood() {
    let place = Place::new();
    std::fs::write(place.at("tree\\.git"), "gitdir: ../main/.git/worktrees/tree\n").unwrap();
    std::fs::write(place.at("main\\.git\\worktrees\\tree\\gitdir"), "../../../../tree/.git\n").unwrap();
    assert!(read(&place.at("main"), &place.at("tree\\b.txt")).is_ok());
}

#[test]
fn large_and_binary_files_stay_bounded() {
    let place = Place::new();
    let cwd = place.at("main");
    std::fs::write(place.at("main\\bin"), [0u8, 1, 2, 3]).unwrap();
    assert!(read(&cwd, "bin").unwrap_err().contains("二进制"));
    std::fs::write(place.at("main\\big.txt"), "汉字内容\n".repeat(200_000)).unwrap();
    let (text, cut) = read(&cwd, "big.txt").unwrap();
    assert!(cut && text.len() as u64 <= FILE_BYTES);
    // 256 MB 的文件只读开头，搜索只看名字。
    let huge = File::create(place.at("main\\huge.log")).unwrap();
    let _ = Command::new("fsutil").args(["sparse", "setflag", &place.at("main\\huge.log")]).output();
    huge.set_len(256 * 1024 * 1024).unwrap();
    let start = Instant::now();
    assert!(read(&cwd, "huge.log").is_err());
    assert_eq!(search(&cwd, "", "huge").unwrap().names, ["huge.log"]);
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn listing_and_search_stop_at_their_limits() {
    let place = Place::new();
    let cwd = place.at("main");
    std::fs::create_dir(place.at("main\\many")).unwrap();
    for i in 0..LIST_ENTRIES + 5 {
        std::fs::write(place.at(&format!("main\\many\\hit{i}")), "").unwrap();
    }
    let (rows, cut) = list(&cwd, "many").unwrap();
    assert_eq!((rows.len(), cut), (LIST_ENTRIES, true));
    let found = search(&cwd, "", "hit").unwrap();
    assert!(found.truncated && found.names.len() + found.lines.len() <= SEARCH_HITS + HITS_PER_FILE);
    // 到时间就带着已有结果返回。
    let late = search_until(&cwd, "", "nothing-matches", Instant::now()).unwrap();
    assert!(late.truncated && late.names.is_empty());
}
