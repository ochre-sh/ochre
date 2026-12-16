// Emit exactly the bytes used by ochre publish for offline release review.
use ochre_project::Project;
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let project = Project::find(&std::env::current_dir()?)?;
    let (_, archive) = project.bundle()?;
    std::io::stdout().lock().write_all(&archive)?;
    Ok(())
}
