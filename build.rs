fn main() {
    #[cfg(windows)]
    {
        let mut resource = winres::WindowsResource::new();
        resource.set_icon("assets/SeshatArchive.ico");
        resource.set("FileDescription", "Seshat Archive");
        resource.set("ProductName", "Seshat Archive");
        resource.set("OriginalFilename", "SeshatArchive.exe");
        resource
            .compile()
            .expect("failed to compile Windows resources");
    }
}
