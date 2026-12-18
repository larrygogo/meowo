fn main() {
    // Windows：本 crate 的单测可执行文件链接了 tauri，引用到只在 comctl32 v6（SxS）里才有的
    // TaskDialogIndirect；没有 manifest 时 loader 解析到 System32 的 v5.82，整个测试套件以
    // STATUS_ENTRYPOINT_NOT_FOUND 秒死。与宿主 build.rs 同一个办法：用全局 linker 参数把宿主那份
    // windows-manifest.xml 嵌进本 crate 的链接产物（lib 本身不链接，只影响单测可执行文件；
    // link-arg 不传给依赖方，宿主二进制仍由宿主自己的 build.rs 嵌入）。
    let windows_msvc = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows_msvc {
        let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("../../windows-manifest.xml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        // 注：/MANIFESTINPUT 的路径不能含空格（link.exe 参数不带引号透传）。
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
    }
}
