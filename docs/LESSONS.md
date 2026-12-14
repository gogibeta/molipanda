Clearance cookie observed with a verification screen still visible -> Report the page as blocked; a cookie alone does not establish access.
Demo returns a dummy response -> Record a test result separately from production verification.
Missing page globals in an isolated JavaScript context -> Check a local fixture in its default context before concluding that scripts did not execute.
Connectivity changes without a change in outcome -> Do not label connectivity the root cause.
Serena reports no active project -> Activate the workspace path before symbol queries.
cfsolve failed on a probe with 'no stored answer' -> The recorded profile is stale; re-record it, do not blame the IP or sitekey.
A vendored crate from a zip can be missing files its Cargo.toml include list drops -> Restore build/ from crates.io before debugging the source.
cfsolve 'probe N matches no known collector' with reference=null and 46 features -> One unimplemented probe kind; its index is random per session, so do not chase the number.
cfsolve 'no stored answer' after the pairing fallback -> The profile is incomplete (23/39), not the code; record a full profile.
Earlier claims about a single missing collector, stale answers or 23/39 coverage -> Superseded: a changed error and stored entry count do not prove a cause, correctness or remaining work.
Resuming on a button click, malformed observation or different tab -> Request a recheck; require stable ready observations from the original tab and origin.
A successful backend report masked the visible-wall flag -> Pass the live observation to the final reporting function; test the actual decision boundary.
Serena activation missing after a checkpoint -> Activate the registered workspace before querying symbols.
Empty filtered Clippy output in Windows PowerShell -> Check the native exit code and use Windows path separators or short unfiltered diagnostics.
An API credential appeared in earlier session commands -> Rotate the exposed credential; never embed credentials in tool calls or project notes.
A vendored solver copy can be stale while its own diagnostics sound precise -> Compare with upstream commits before designing fixes.
cf_clearance still walled after cookie + UA alignment -> Clearance is bound to the solver's TLS identity, not just cookies and UA.
A production form accepted an injected Turnstile token -> Token injection works; validate the site's confirmation, not the widget alone.
Cleared page reported blocked -> Finalize against a fresh observation; never the probe taken before a backend reload.
cf_clearance walled in Moli but not in curl -> Cookie is bound to IP+UA; set .domain, align UA, bypass cache, wait for a real title.
Chrome-only engine fix assumed for managed challenges -> Diagnose with curl first; this was a controller bug.
