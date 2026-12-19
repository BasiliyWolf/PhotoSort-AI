fn main() {
    slint_build::compile("ui/main.slint").expect("compile Slint UI");
    println!("cargo:rerun-if-changed=assets/app.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set("ProductName", "PhotoSort AI");
        res.set("FileDescription", "PhotoSort AI - Local photo organizer");
        res.compile().expect("embed Windows resources");
    }
}
