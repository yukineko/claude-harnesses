//! Shared profile-layer read for the profile-gated rules (B4 `prod_destructive`, B2
//! `secrets`): `<HOME>/.config/harness/profile/{baseline,user}.toml` plus the repo layer
//! `scoped_dir(<HOME>/.config/harness/profile/repos, scope)/profile.toml`, composed by
//! `harness_core::profile`. Callers invoke it only once a command/path is already seen
//! to be relevant, so unrelated calls do no profile IO.

use std::path::Path;

use harness_core::profile::{LayerRead, Profile};
use harness_core::verdict::Determination;

pub(super) fn load_profile(who: &str, cwd: &Path) -> Determination<Profile> {
    let home = harness_core::config::home();
    if home.as_os_str().is_empty() || home == Path::new(harness_core::config::UNDETERMINED_HOME) {
        return Determination::undetermined(format!("{who}: HOME is not determined"));
    }
    let dir = home.join(".config/harness/profile");
    let baseline = harness_core::profile::load_layer(&dir.join("baseline.toml"));
    let user = harness_core::profile::load_layer(&dir.join("user.toml"));
    // Outside any git work tree no repo layer can apply: Absent. Inside one, a scope
    // that cannot be resolved is Undetermined (never an empty layer).
    let in_repo = cwd.ancestors().any(|a| a.join(".git").exists());
    let repo = match harness_core::scope::resolve(cwd) {
        Determination::Undetermined(_) if !in_repo => LayerRead::Absent,
        Determination::Known(scope) => {
            let d = harness_core::scope::scoped_dir(&dir.join("repos"), &scope);
            harness_core::profile::load_layer(&d.join("profile.toml"))
        }
        Determination::Undetermined(why) => LayerRead::Undetermined(why),
    };
    harness_core::profile::compose(&baseline, &user, &repo)
}
