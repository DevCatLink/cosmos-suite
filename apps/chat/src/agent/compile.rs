//! Makes a Windows program out of C# files in a folder. The compiler is Microsoft's (Roslyn, in the folder `csharp`
//! beside the app); the libraries are those of .NET Framework 4.8, which is a part of Windows. The compiler only
//! translates: project files and scripts, which could run something, are not looked at. Nothing is started here.
use std::fmt::Write as _;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use super::folders;
use super::programs;
use super::run::Waiter;

/// Newer parts of the language that `csharp/Support.cs` adds. A program that brings one itself keeps its own.
const ADDED: [&str; 10] = ["Index", "Range", "ModuleInitializerAttribute", "IsExternalInit", "RequiredMemberAttribute", "CompilerFeatureRequiredAttribute", "CallerArgumentExpressionAttribute",
    "RuntimeHelpers", "SetsRequiredMembersAttribute", "TargetFramework"];
const LIBRARIES: [&str; 23] = ["mscorlib", "System", "System.Core", "System.Data", "System.Drawing", "System.IO.Compression", "System.IO.Compression.FileSystem", "System.Management", "System.Net.Http", "System.Numerics",
    "System.Runtime.Serialization", "System.Security", "System.Web.Extensions", "System.Windows.Forms", "System.Xaml", "System.Xml", "System.Xml.Linq", "Microsoft.CSharp",
    "WPF\\WindowsBase", "WPF\\PresentationCore", "WPF\\PresentationFramework", "WPF\\System.Speech", "WPF\\UIAutomationTypes"];
/// Files that can be put into the program, if its code names them.
const PARTS: [&str; 16] = ["png", "jpg", "jpeg", "gif", "bmp", "ico", "svg", "wav", "ttf", "otf", "json", "csv", "txt", "xaml", "html", "css"];

/// The name of a class in Support.cs, so it is in every program built here.
const MARK: &[u8] = b"CosmosStart";

pub struct Built { pub exe: PathBuf, pub text: String, /// It has no window of its own.
    pub console: bool }

/// The file the program will be. The folder's name is the program's name.
pub fn target(dir: &Path) -> Result<PathBuf, String> {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("Give the folder that holds the .cs files.")?;
    Ok(dir.join("build").join(format!("{name}.exe")))
}

fn framework() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os("SystemRoot")?).join("Microsoft.NET");
    ["Framework64", "FrameworkArm64", "Framework"].iter().map(|f| d.join(f).join("v4.0.30319")).find(|f| f.join("WPF\\PresentationFramework.dll").is_file())
}

/// Does the code declare a type with this name?
fn declares(code: &str, name: &str) -> bool {
    ["class", "struct"].iter().any(|k| code.match_indices(k).any(|(i, _)| code[i + k.len()..].strip_prefix(' ').and_then(|r| r.trim_start().strip_prefix(name)).is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_'))))
}

pub fn build(dir: &Path, wait: &Waiter) -> Result<Built, String> {
    if !dir.is_dir() { return Err(if dir.extension().is_some() { "Give the folder that holds the .cs files, not a file.".into() } else { format!("The folder {} doesn't exist.", dir.display()) }); }
    let csharp = std::env::current_exe().ok().map(|e| e.with_file_name("csharp")).filter(|d| d.join("csc.exe").is_file()).ok_or("The C# compiler is missing: the folder csharp beside Cosmos AI. The user has to install Cosmos AI again.")?;
    let net = framework().ok_or("Windows' .NET Framework 4.8 was not found on this PC.")?;
    let (mut code, mut others, mut size) = (Vec::new(), Vec::new(), 0);
    folders::walk(dir, &mut |p, m| {
        let end = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if end == "cs" { size += m.len(); code.push(p.to_path_buf()); } else if PARTS.contains(&end.as_str()) && m.len() < 32 << 20 { others.push(p.to_path_buf()); }
        code.len() <= 400 && size < 20 << 20 && others.len() < 4000
    });
    if code.is_empty() { return Err(format!("There is no .cs file in {}. Write the program in C# first, for example {}\\App.cs.", dir.display(), dir.display())); }
    if code.len() > 400 || size >= 20 << 20 { return Err("These are too many files for one program. Give the folder of the program itself.".into()); }
    code.sort();
    let all = code.iter().map(|p| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("{} can't be read: {e}", p.display()))).collect::<Result<Vec<_>, _>>()?.join("\n");
    let named = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(x) = others.iter().find(|p| named(p).to_lowercase().ends_with(".xaml") && std::fs::read_to_string(p).is_ok_and(|s| s.contains("x:Class"))) {
        return Err(format!("{} can't be used: XAML files are not compiled here. Build the window in C# code in the .cs file, delete the .xaml file and call build_program again.", named(x)));
    }
    let mut parts: Vec<(String, PathBuf)> = Vec::new();
    for p in others { let n = named(&p); if all.contains(&n) && !parts.iter().any(|x| x.0 == n) { parts.push((n, p)); } }

    let exe = target(dir)?;
    let out = exe.parent().unwrap_or(dir).to_path_buf();
    std::fs::create_dir_all(&out).map_err(|e| format!("The folder build can't be created: {e}"))?;
    let console = !all.contains("System.Windows") && !all.contains("System.Drawing") && !all.contains("Ui.");
    let new = exe.with_extension("exe.new");
    let mut a = String::from("/nologo\n/nostdlib\n/langversion:latest\n/optimize-\n/warn:0\n/utf8output\n/preferreduilang:en-US\n/codepage:65001\n/debug:embedded\n/platform:anycpu\n");
    let _ = writeln!(a, "/target:{}\n\"/out:{}\"\n\"/win32manifest:{}\"", if console { "exe" } else { "winexe" }, new.display(), csharp.join("app.manifest").display());
    // not optimized, so that an error names the right line; small programs don't get slower from it
    // the program must not tell where on this PC it was made
    let _ = writeln!(a, "\"/pathmap:{}=src\"", dir.display());
    let icon = dir.join("app.ico");
    if icon.is_file() { let _ = writeln!(a, "\"/win32icon:{}\"", icon.display()); }
    for l in LIBRARIES { let f = net.join(format!("{l}.dll")); if f.is_file() { let _ = writeln!(a, "\"/r:{}\"", f.display()); } }
    for t in ADDED { if declares(&all, t) || t == "TargetFramework" && all.contains("TargetFramework(") { let _ = writeln!(a, "/define:HAS_{t}"); } }
    for (n, p) in &parts { let _ = writeln!(a, "\"/resource:{},{n}\"", p.display()); }
    for p in &code { let _ = writeln!(a, "\"{}\"", p.strip_prefix(dir).unwrap_or(p).display()); }
    let _ = writeln!(a, "\"{}\"", csharp.join("Support.cs").display());
    let list = out.join("files.rsp");
    std::fs::write(&list, a).map_err(|e| format!("The folder build can't be used: {e}"))?;
    let r = programs::start(Command::new(csharp.join("csc.exe")).arg("/noconfig").arg(format!("@{}", list.display())).current_dir(dir).creation_flags(0x0800_0000), Duration::from_secs(180), wait);
    let _ = std::fs::remove_file(&list);
    let (result, text) = r.inspect_err(|_| _ = std::fs::remove_file(&new))?;
    if result != 0 { let _ = std::fs::remove_file(&new); return Err(errors(&text, dir, &code)); }
    // a program that isn't from here is not simply written over
    if std::fs::read(&exe).is_ok_and(|b| !b.windows(MARK.len()).any(|w| w == MARK)) 
        && let Err(e) = super::tools::put_away(&exe) { let _ = std::fs::remove_file(&new); return Err(format!("There is another program with this name already. {e}")); }
    // Windows keeps a program's file while it runs, and lets go of it a moment after its end
    let t = Instant::now();
    while let Err(e) = std::fs::rename(&new, &exe) {
        if t.elapsed() > Duration::from_secs(2) || !wait.sleep(100) {
            let _ = std::fs::remove_file(&new);
            return Err(if exe.exists() { format!("{} is still open. Close its window with close_window, then call build_program again.", named(&exe)) } else { format!("The program can't be saved: {e}") });
        }
    }
    let _ = std::fs::remove_file(out.join("crash.txt")); // of the version before
    let mut text = format!("Built without errors: {} ({}).", exe.display(), super::tools::size(std::fs::metadata(&exe).map_or(0, |m| m.len())));
    if !parts.is_empty() { let _ = write!(text, " These files are inside, get them with typeof(...).Assembly.GetManifestResourceStream(name): {}.", parts.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ")); }
    text.push_str(" Start it with open_item to see if it works.");
    Ok(Built { exe, text, console })
}

/// What the compiler complains about, with the lines, so that the model can correct them without reading the file again.
/// The same complaint in several places counts once.
fn errors(text: &str, dir: &Path, code: &[PathBuf]) -> String {
    const MAX: usize = 7;
    struct Error { what: String, id: String, file: String, lines: Vec<usize> }
    let (mut found, mut all, mut hints) = (Vec::<Error>::new(), 0, Vec::new());
    for l in text.lines() {
        // App.cs(12,5): error CS1002: ; expected
        let Some((at, what)) = l.split_once(": error ").or_else(|| Some(("", l.strip_prefix("error ")?))) else { continue };
        all += 1;
        let (file, line) = at.strip_suffix(')').and_then(|a| a.rsplit_once('(')).and_then(|(f, n)| Some((f, n.split(',').next()?.parse().ok()?))).unwrap_or(("", 0));
        if let Some(h) = hint(what) && !hints.contains(&h) { hints.push(h); }
        let (id, what) = what.split_once(": ").unwrap_or(("", what));
        // one mistake often brings several complaints about its line; the first one is the real one
        if line > 0 && found.iter().any(|e| e.file == file && e.lines.contains(&line)) { continue; }
        match found.iter_mut().find(|e| e.what == what && e.file == file) {
            Some(e) => e.lines.push(line),
            None => found.push(Error { what: what.into(), id: id.into(), file: file.into(), lines: vec![line] }),
        }
    }
    if all == 0 { return format!("The compiler didn't work. {}", text.lines().next().unwrap_or("")); }
    let mut out = format!("{all} error{} in the code. Correct {} with edit_file, then call build_program again.", if all == 1 { "" } else { "s" }, if all == 1 { "it" } else { "them all" });
    for e in found.iter().take(MAX) {
        if e.file.is_empty() { let _ = write!(out, "\n{} ({})", e.what, e.id); continue; }
        let _ = write!(out, "\n{} line {}: {} ({})", e.file, e.lines[0], e.what, e.id);
        let file = code.iter().find(|p| p.strip_prefix(dir).is_ok_and(|r| r == Path::new(&e.file)));
        if let Some(s) = file.and_then(|p| std::fs::read(p).ok()) && let Some(l) = String::from_utf8_lossy(&s).lines().nth(e.lines[0] - 1) { let _ = write!(out, "\n    {}", l.trim().chars().take(200).collect::<String>()); }
        if e.lines.len() > 1 { let _ = write!(out, "\n    the same in line {}", e.lines[1..].iter().take(8).map(|n| n.to_string()).collect::<Vec<_>>().join(", ")); }
    }
    if found.len() > MAX { let _ = write!(out, "\nand {} other errors, which may come from the first ones", found.len() - MAX); }
    for h in hints { let _ = write!(out, "\nNote: {h}"); }
    out
}

/// What the compiler's words don't say. `what`: the error's number and text.
fn hint(what: &str) -> Option<&'static str> {
    let has = |s: &str| what.contains(s);
    if has("'Json' does not exist") || has("'JsonSerializer'") || has("'Newtonsoft'") { return Some("There are no packages. For JSON use System.Web.Script.Serialization.JavaScriptSerializer with Serialize and Deserialize<T>."); }
    if has("'InitializeComponent'") { return Some("There is no XAML here. Create the controls in the constructor and set Content."); }
    if has("The name 'Ui' does not exist") || has("The name 'Cosmos' does not exist") { return Some("The file Cosmos.cs, which holds the look, is missing in this folder. Tell the user to copy it there."); }
    if has("CS0103") { return Some("What several methods use has to be declared as a field of the class, for example: TextBox minutes; and then set with minutes = new TextBox(); without its type."); }
    if has("CS0104") { return Some("Two libraries have a type with this name. Write it in full, for example System.Windows.Controls.Button, or remove one using line."); }
    if has("CS5001") { return Some("The program needs a start: [STAThread] static void Main() in one class."); }
    if has("CS0017") { return Some("Only one Main is allowed in all .cs files of the folder."); }
    if has("'Microsoft.UI") || has("'Avalonia'") || has("'UI' does not exist in the namespace 'Windows'") { return Some("Only WPF (System.Windows) and Windows Forms are here."); }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_come_with_their_lines() {
        let d = std::env::temp_dir().join(format!("cosmos-errors-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("App.cs"), "class A\n{\n    int x = \"a\"\n}\n").unwrap();
        let e = errors("App.cs(3,16): error CS1002: ; expected\r\nApp.cs(3,13): error CS0029: Cannot\r\nApp.cs(1,2): error CS0103: The name 'b' does not exist\r\nApp.cs(2,2): error CS0103: The name 'b' does not exist\r\nerror CS5001: Program does not contain a static 'Main' method\r\n", &d, &[d.join("App.cs")]);
        println!("{e}");
        assert!(e.starts_with("5 errors in the code. Correct them all") && e.contains("App.cs line 3: ; expected (CS1002)\n    int x = \"a\"\n") && !e.contains("Cannot") && e.contains("Note: The program needs a start"));
        assert!(e.contains("App.cs line 1: The name 'b' does not exist (CS0103)\n    class A\n    the same in line 2\n") && e.contains("\nProgram does not contain a static 'Main' method (CS5001)\n") && e.contains("a field of the class"));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn own_types_are_kept() {
        let s = "namespace X { class IsExternalInit { } public struct  Index<T> {} class RangeBar {} }";
        assert!(declares(s, "IsExternalInit") && declares(s, "Index") && !declares(s, "Range"));
    }

    /// Needs the folder csharp beside the test program and .NET's libraries, so it is only run by hand.
    #[test]
    #[ignore]
    fn builds() {
        let d = std::env::temp_dir().join(format!("cosmos-build-{}\\My app", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("img")).unwrap();
        let w = Waiter::default();
        assert!(build(&d, &w).is_err_and(|e| e.contains("no .cs file")));
        std::fs::write(d.join("App.cs"), "using System.Windows;\nnamespace System.Runtime.CompilerServices { class IsExternalInit { } }\nrecord R(int A);\nclass P { [STAThread] static void Main() { MessageBox.Show(typeof(P).Assembly.GetManifestResourceStream(\"a.txt\").Length + \"é\") } }").unwrap();
        std::fs::write(d.join("img\\a.txt"), "12345").unwrap();
        std::fs::write(d.join("img\\private.txt"), "secret").unwrap();
        let e = build(&d, &w).err().unwrap();
        println!("{e}");
        assert!(e.contains("App.cs line 4: ; expected"));
        let s = std::fs::read_to_string(d.join("App.cs")).unwrap().replace("é\") }", "é\"); }");
        std::fs::write(d.join("App.cs"), s).unwrap();
        for _ in 0..2 {
            let b = build(&d, &w).map_err(|e| panic!("{e}")).ok().unwrap();
            println!("{}", b.text);
            assert!(!b.console && b.exe == d.join("build\\My app.exe") && b.text.contains("a.txt") && !b.text.contains("private"));
        }
        let b = std::fs::read(d.join("build\\My app.exe")).unwrap();
        let user = d.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        for t in [user.clone().into_bytes(), user.encode_utf16().flat_map(|c| c.to_le_bytes()).collect()] { assert!(!b.windows(t.len()).any(|w| w == t), "the program names its folder"); }
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
    }
}
