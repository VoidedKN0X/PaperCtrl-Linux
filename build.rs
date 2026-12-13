fn main() {
    glib_build_tools::compile_resources(&["data"], "data/resources.gresource.xml", "paperctrl.gresource");
    // Native PDF rendering (poppler-glib, already on the phone with the GNOME stack).
    println!("cargo:rustc-link-lib=poppler-glib");
}
