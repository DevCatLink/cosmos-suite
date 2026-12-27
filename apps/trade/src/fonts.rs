//! Windows' own fonts, memory-mapped (no copy in our memory).

fn mapped(names: &[&str]) -> Option<egui::FontData> {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts");
    names.iter().find_map(|n| {
        let f = std::fs::File::open(dir.join(n)).ok()?;
        // Windows' font files don't change while they are in use; the mapping lives as long as the app
        let m: &'static memmap2::Mmap = Box::leak(Box::new(unsafe { memmap2::Mmap::map(&f) }.ok()?));
        Some(egui::FontData::from_static(m))
    })
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut first = Vec::new();
    let mut last = Vec::new();
    let mut add = |key: &str, names: &[&str]| -> bool {
        match mapped(names) { Some(d) => { fonts.font_data.insert(key.into(), d.into()); true } None => false }
    };
    if add("segoe", &["SegUIVar.ttf", "segoeui.ttf"]) { first.push("segoe"); }
    let bold = add("segoe-bold", &["segoeuib.ttf"]);
    if add("icons", &["SegoeIcons.ttf", "segmdl2.ttf"]) { last.push("icons"); }
    let prop = fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap();
    for (i, k) in first.iter().enumerate() { prop.insert(i, k.to_string()); }
    prop.extend(last.iter().map(|k| k.to_string()));
    let mut b = if bold { vec!["segoe-bold".to_string()] } else { Vec::new() };
    b.extend(prop.clone());
    fonts.families.insert(egui::FontFamily::Name("bold".into()), b);
    ctx.set_fonts(fonts);
}
