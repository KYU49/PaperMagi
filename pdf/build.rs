fn main() {
    // 文言は実行ファイルに埋め込まれる。文言だけを変えたときも作り直す
    println!("cargo:rerun-if-changed=../locales");
}
