//! Gives the program its icon and version. Only Microsoft's tools can do it;
//! with others the program works the same without them.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/brand/icon.ico");
    #[cfg(target_env = "msvc")]
    winresource::WindowsResource::new()
        .set_icon("../../assets/brand/icon.ico")
        .set("ProductName", "SaveBridge")
        .set("FileDescription", "SaveBridge")
        .compile()
        .expect("the icon could not be added");
}
