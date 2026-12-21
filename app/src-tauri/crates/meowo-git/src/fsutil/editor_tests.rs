use super::editor::{self, PAGE_BYTES};
use std::fs;
use std::time::Instant;

fn fixture(data: &[u8]) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("data.txt"), data).unwrap();
    let cwd = dir.path().to_str().unwrap().to_owned();
    (dir, cwd)
}

#[test]
fn editor_pages_roundtrip_boundaries_and_untouched_bytes() {
    let source = "\u{feff}".to_owned()
        + &"x".repeat(PAGE_BYTES - 4)
        + "🦀\r\n"
        + &"中文\r\n".repeat(PAGE_BYTES / 2)
        + "last\r\n";
    let (dir, cwd) = fixture(source.as_bytes());
    let opened = editor::open(&cwd, "data.txt").unwrap();
    assert!(opened.pages.len() > 3 && opened.text.len() <= PAGE_BYTES);
    let mut text = String::new();
    for page in &opened.pages {
        let value = editor::read_page(&cwd, "data.txt", page, opened.gbk).unwrap();
        assert!(!value.ends_with('\r'));
        text.push_str(&value);
    }
    assert_eq!(text, source);
    let last = opened.pages.len() - 1;
    let start = opened.pages[last].start as usize;
    editor::save_pages(
        &cwd,
        "data.txt",
        &opened.revision,
        false,
        vec![(last as u32, "tail\n".into()), (0, "first".into())],
    )
    .unwrap();
    let saved = fs::read_to_string(dir.path().join("data.txt")).unwrap();
    assert_eq!(
        saved,
        "\u{feff}first".to_owned() + &source[opened.text.len()..start] + "tail\r\n"
    );
}

#[test]
fn editor_pages_detect_unseen_change_and_invalid_edits() {
    let source = "a".repeat(PAGE_BYTES * 3);
    let (dir, cwd) = fixture(source.as_bytes());
    let opened = editor::open(&cwd, "data.txt").unwrap();
    let save = |changes| editor::save_pages(&cwd, "data.txt", &opened.revision, false, changes);
    assert!(save(vec![(0, "a".into()), (0, "b".into())]).is_err());
    assert!(save(vec![(10, "x".into())]).is_err());
    assert!(save(vec![(1, "bad\0".into())]).is_err());
    let path = dir.path().join("data.txt");
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    let mut updated = source.into_bytes();
    updated[PAGE_BYTES * 2 + 200] = b'b';
    fs::write(&path, &updated).unwrap();
    assert!(editor::read_page(&cwd, "data.txt", &opened.pages[2], false).is_err());
    assert_eq!(
        save(vec![(0, "draft".into())]).unwrap_err(),
        "files/changed"
    );
    assert_eq!(fs::read(&path).unwrap(), updated);
    updated[PAGE_BYTES * 2 + 200] = 0;
    fs::write(&path, updated).unwrap();
    assert_eq!(
        editor::open(&cwd, "data.txt").unwrap_err(),
        "files/not_editable"
    );
}

#[test]
fn editor_pages_handle_gbk_after_ascii_and_split_characters() {
    let mut bytes = vec![b'a'; PAGE_BYTES - 1];
    bytes.extend_from_slice(b"\xd6\xd0\xce\xc4\r\n");
    let (dir, cwd) = fixture(&bytes);
    let opened = editor::open(&cwd, "data.txt").unwrap();
    assert!(opened.gbk);
    assert_eq!(
        editor::read_page(&cwd, "data.txt", &opened.pages[1], true).unwrap(),
        "中文\r\n"
    );
    assert!(editor::save_pages(
        &cwd,
        "data.txt",
        &opened.revision,
        true,
        vec![(1, "𝄞".into())]
    )
    .is_err());
    editor::save_pages(
        &cwd,
        "data.txt",
        &opened.revision,
        true,
        vec![(1, "中文!\n".into())],
    )
    .unwrap();
    assert!(fs::read(dir.path().join("data.txt"))
        .unwrap()
        .ends_with(b"\xd6\xd0\xce\xc4!\r\n"));
}

#[test]
fn editor_pages_limit_line_density_even_below_preview_limit() {
    let source = "x\n".repeat(50_000);
    let (_dir, cwd) = fixture(source.as_bytes());
    let opened = editor::open(&cwd, "data.txt").unwrap();
    assert!(opened.text.lines().count() <= 8192);
    assert!(opened.pages.len() >= 7);
    let mut rebuilt = String::new();
    for page in &opened.pages {
        rebuilt.push_str(&editor::read_page(&cwd, "data.txt", page, false).unwrap());
    }
    assert_eq!(rebuilt, source);
}

#[test]
fn editor_pages_large_file_keeps_transfer_bounded() {
    let (dir, cwd) = fixture(&[]);
    let path = dir.path().join("data.txt");
    let chunk = "0123456789abcde\n".repeat(65536);
    {
        use std::io::Write;
        let mut file = fs::File::create(&path).unwrap();
        for _ in 0..32 {
            file.write_all(chunk.as_bytes()).unwrap();
        }
    }
    let started = Instant::now();
    let opened = editor::open(&cwd, "data.txt").unwrap();
    let indexed = started.elapsed();
    let last = opened.pages.len() - 1;
    let now = Instant::now();
    let tail = editor::read_page(&cwd, "data.txt", &opened.pages[last], false).unwrap();
    let read = now.elapsed();
    assert_eq!(tail.len(), 8192 * 16);
    assert_eq!(opened.text.len(), 8192 * 16);
    let now = Instant::now();
    editor::save_pages(
        &cwd,
        "data.txt",
        &opened.revision,
        false,
        vec![(last as u32, "tail".into())],
    )
    .unwrap();
    let save = now.elapsed();
    assert_eq!(
        fs::metadata(&path).unwrap().len(),
        opened.pages[last].start + 4
    );
    eprintln!("32 MiB: index {indexed:?}, last page {read:?}, save {save:?}, first text {} bytes, {} pages", opened.text.len(), opened.pages.len());
}
