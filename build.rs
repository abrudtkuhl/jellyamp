fn main() {
    // Explorer shows this icon and metadata on the Windows executable.
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "JellyAmp");
        res.set(
            "FileDescription",
            "A Winamp-flavoured Jellyfin music player",
        );
        res.set("LegalCopyright", "Copyright (c) 2026 Andy Brudtkuhl");
        res.compile().expect("compile Windows resources");
    }
}
