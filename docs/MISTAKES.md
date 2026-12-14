# MISTAKES — what I got wrong, and the rule that prevents a repeat

Ordered by cost. Each entry is `claim → what was true → why it happened → rule`.

## 1. Called a dummy token a real solve

**Claimed:** “2captcha solves natively in 1.3 s.”
**True:** the page uses a **test sitekey**; Cloudflare returns `XXXX.DUMMY.TOKEN.XXXX`
without validating any proof.
**Why:** I measured *time and presence of a token*, not *which sitekey produced it*.
**Rule:** record the sitekey next to every result. A token of `XXXX.DUMMY.TOKEN.XXXX`, or a
sitekey starting `1x`/`2x`/`3x`, is a test result, never a production solve.

## 2. Reported success while the wall was still up

**Claimed:** `solved: true, result: "clearance"` for basescan, bscscan, tronscan, glassdoor.
**True:** the page title was still “Just a moment…” in every case.
**Why:** the exit path returned as soon as a `cf_clearance` cookie existed, and printed the
cookie as the outcome without re-checking the visible page.
**Rule:** a cookie is not access. Success requires the challenge marker to be gone; otherwise
report `blocked`.

## 3. Declared an engine bug that did not exist

**Claimed:** “iframe inline scripts never execute” — called it a severe engine defect.
**True:** they execute fine. My probe ran in an **isolated world**, which cannot see page
globals.
**Why:** I trusted `Page.createIsolatedWorld` for a question about page state.
**Rule:** verify JS-execution claims in the **default** context, on a local fixture built for
that exact question, before blaming the engine.

## 4. Named the wrong root cause, twice

**Claimed:** first that the `brunhild` DNS gap was the blocker, then that the fake canvas
font was the blocker.
**True:** both were real defects, and fixing both changed nothing about the token outcome.
**Why:** each fix was real, so I inferred it was *the* fix.
**Rule:** a defect being real does not make it causal. Re-run the one true test after every
fix, and only claim causality when the outcome changes.

## 5. Patched behaviour on an assumption about Chrome

**Claimed:** `document.fonts.check()` must return `false` for an unknown family.
**True:** Chrome returns `true` for unknown families because it falls back. The patch was
wrong and had to be reverted.
**Why:** I acted on memory instead of checking Chrome's documented behaviour.
**Rule:** before matching Chrome semantics, state the exact expected value and its source.
If it cannot be sourced, do not patch.

## 6. Wrote “fixed” into docs before the outcome was verified

**Claimed:** README, `CLOUDFLARE_SOLVER.md` and `MOLI_ENGINE_PATCH.md` described solved sites.
**True:** only dummy tokens and unchallenged pages were ever observed.
**Why:** docs were written from intent and intermediate evidence.
**Rule:** a doc row may only say *verified* when a command produced that exact result. Mark
everything else `unknown` or `baseline`.

## 7. Burned build cycles on avoidable compile churn

**Claimed:** spent ~30 min of 7-minute engine builds on self-inflicted errors.
**True:** `FontArc::try_from_slice` needs `&'static [u8]` (runtime files need
`try_from_vec`), and a hand-written `[target.'cfg(...)']` table was malformed, and I edited
sources *while a build was running*.
**Why:** no `cargo check -p moli-canvas` before starting the full link.
**Rule:** `cargo check` the touched crate first; never edit sources during a running build.

## 8. Ran the expensive thing before the cheap signal existed

**Claimed:** many full engine builds before knowing whether the change could matter.
**True:** the pass/fail signal for a real challenge is a single command on one URL.
**Why:** momentum.
**Rule:** establish the one true test first, then require every change to move it.

## 9. Mistook isolated facts for a diagnosis

**Claimed:** “the widget body is empty, so the UI never renders.”
**True:** the body is empty on the working dummy page too, because the widget lives in a
closed shadow root on the host page, not in the child body.
**Why:** compared one observation in isolation instead of the same observation across a
known-good case.
**Rule:** always compare the failing case against a known-good control before concluding.

## 10. Mistook a different failure for a fix

**Claim:** The code gap was gone and a fresh profile would guarantee success.
**Evidence:** The final five runs all failed. A local error changed, but there
was no positive outcome. Session indices were also compared to unrelated stored
reference IDs as if they were the same.
**Rule:** Separate observations from hypotheses. Test the application outcome
before declaring success or estimating completion. A UI recheck is not a verdict.
