// Rebuild when a file is added to rules/. Edits to existing rule files
// already trigger a rebuild through bree::rules!.
fn main() {
    println!("cargo::rerun-if-changed=rules");
}
