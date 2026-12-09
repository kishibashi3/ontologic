//! ontologic のバイナリ。起動すると版を表示して終わる。

fn main() {
    println!("ontologic {}", ontologic_core::version());
}
