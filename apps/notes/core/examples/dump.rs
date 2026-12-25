//! Shows what is read from a Word file: `cargo run --example dump file.docx`
fn main() {
    let b = std::fs::read(std::env::args().nth(1).expect("a .docx file")).unwrap();
    let (d, lost) = cosmos_notes_core::docx::read(&b).unwrap();
    let n = d.numbers();
    for (i, p) in d.paras.iter().enumerate() { println!("{:?} {:?} {:?} #{} ind {} b {:?} a {:?} l {:?} | {}", p.place, p.style, p.list, n[i], p.indent, p.before, p.after, p.line, p.text); }
    println!("{:?}\n{:?}\nstyles {:?}\nlost: {lost:?}\nitems {:?}", d.page, d.tables, d.styles, d.items);
}
