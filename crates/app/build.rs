//! The program's icon and name, for Windows.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let mut about = winresource::WindowsResource::new();
        about
            .set_icon("../../assets/icon.ico")
            .set("ProductName", "Trigglow Studio")
            .set("FileDescription", "Trigglow Studio")
            .set("LegalCopyright", "Trigglow Studios, GPL-3.0-or-later");
        about.compile().expect("the program's icon");
    }
}
