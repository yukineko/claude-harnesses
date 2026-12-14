use super::*;

/// One counted (current-epoch) ledger record, as `fde deliver` sees it.
#[derive(Debug, Clone)]
pub(crate) struct ViewRecord {
    /// 1-based position in the ledger (the `EV-<n>` of the documents).
    pub position: usize,
    pub kind: Kind,
    pub cmd: String,
    pub exit_code: i32,
    /// Target HEAD observed before `CMD` ran.
    pub head: String,
    /// Whether the target work tree was dirty then.
    pub dirty: bool,
    /// The ledger's `confinement` field, unparsed.
    pub confinement: Option<String>,
    /// For a RED carried over from an earlier ratification (spec fde-change):
    /// the first 8 hex digits of the spec fingerprint it was recorded under.
    pub carried: Option<String>,
    /// fde-t22: source OS and host name of an imported record (self-declared).
    pub imported_os: Option<String>,
    pub imported_host: Option<String>,
}

/// The ledger judged exactly as `fde report` judges it (same `evaluated`, same
/// history rule), with the counted records of each requirement in ledger order.
#[derive(Debug)]
pub(crate) struct View {
    pub spec: RatifiedSpec,
    /// Requirement ids in spec order, each with its counted records.
    pub reqs: Vec<(String, Vec<ViewRecord>)>,
    /// Records of an earlier ratification (not counted).
    pub stale: usize,
}

/// `Undetermined` whenever `fde report` would be, and also for a counted
/// record without a head or a dirty flag (it cannot be placed on a commit).
#[track_caller]
pub(crate) fn delivery_view(target: &ResolvedTarget, state_dir: &Path) -> Determination<View> {
    delivery_view_with(target, state_dir, crate::git::path_git)
}

/// [`delivery_view`] with an explicit git spawner.
#[track_caller]
pub(crate) fn delivery_view_with(
    target: &ResolvedTarget,
    state_dir: &Path,
    mk: crate::git::GitCmd,
) -> Determination<View> {
    let (spec, ev) = match evaluated(target, state_dir) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if let Determination::Undetermined(why) = check_history(target, &spec, &ev, mk) {
        return Determination::Undetermined(why);
    }
    let ledger = match read_ledger(&ledger_path(target, state_dir)) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let mut reqs = Vec::new();
    for ((id, _), recs) in ev.states.iter().zip(&ev.records) {
        let mut out = Vec::new();
        for at in recs {
            let Some(rec) = ledger.records.get(at.index) else {
                return Determination::undetermined(format!(
                    "evidence record #{} is missing from the ledger",
                    at.index + 1
                ));
            };
            let (Some(head), Some(dirty)) = (rec.head.clone(), rec.dirty) else {
                return Determination::undetermined(format!(
                    "evidence record EV-{} for {id} has no head or dirty flag",
                    at.index + 1
                ));
            };
            out.push(ViewRecord {
                position: at.index + 1,
                kind: rec.kind,
                cmd: rec.cmd.clone(),
                exit_code: rec.exit_code,
                head,
                dirty,
                confinement: rec.confinement.clone(),
                imported_os: rec.imported_from.as_ref().map(|o| o.os.clone()),
                imported_host: rec.imported_from.as_ref().map(|o| o.hostname.clone()),
                carried: at.carried_from.as_ref().map(|_| {
                    spec.carried
                        .iter()
                        .find(|c| c.index == at.index)
                        .map(|c| c.fingerprint.chars().take(8).collect::<String>())
                        .unwrap_or_default()
                }),
            });
        }
        reqs.push((id.clone(), out));
    }
    Determination::known(View {
        spec,
        reqs,
        stale: ev.stale,
    })
}
