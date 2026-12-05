fn main() {
    slint_build::compile("ui/main.slint").expect("Slint build failed");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/ffsake.ico");
        res.set("ProductName", "FFsake");
        res.set("FileDescription", "FFsake - FFmpeg Command Studio");
        res.compile().expect("Failed to compile Windows resources");
    }
}
