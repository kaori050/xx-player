fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=images/logo.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set("ProductName", "XX Player")
            .set("FileDescription", "XX Player")
            .set("OriginalFilename", "xx-player.exe")
            .set_icon("images/logo.ico")
            .compile()?;
    }
    Ok(())
}
