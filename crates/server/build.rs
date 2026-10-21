// Genbyg serveren når frontend-buildet (Trunk dist) ændrer sig, så de indlejrede filer er friske.
fn main() {
    println!("cargo:rerun-if-changed=../web/dist");
}

