Clearance cookie observed with a verification screen still visible -> Report the page as blocked; a cookie alone does not establish access.
Demo returns a dummy response -> Record a test result separately from production verification.
Missing page globals in an isolated JavaScript context -> Check a local fixture in its default context before concluding that scripts did not execute.
Connectivity changes without a change in outcome -> Do not label connectivity the root cause.
Serena reports no active project -> Activate the workspace path before symbol queries.
cfsolve failed on a probe with 'no stored answer' -> The recorded profile is stale; re-record it, do not blame the IP or sitekey.
A vendored crate from a zip can be missing files its Cargo.toml include list drops -> Restore build/ from crates.io before debugging the source.
cfsolve 'probe N matches no known collector' with reference=null and 46 features -> One unimplemented probe kind; its index is random per session, so do not chase the number.
cfsolve 'no stored answer' after the pairing fallback -> The profile is incomplete (23/39), not the code; record a full profile.
