//! Embeds the Windows icon and file metadata. No-op on other platforms.
fn main() {
    println!("cargo:rerun-if-changed=../packaging/icons/latch.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../packaging/icons/latch.ico");
        res.set("ProductName", "Latch");
        res.set("FileDescription", "Latch");
        res.set("CompanyName", "webhookstudios");
        res.set("LegalCopyright", "webhookstudios. MIT.");
        if let Err(e) = res.compile() {
            println!("cargo:warning=No Windows icon: {e}");
        }
    }
}
