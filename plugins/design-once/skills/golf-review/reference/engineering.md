# Engineering judgement

Use [golf-cad](../../golf-cad/SKILL.md) for commands and measurements, and
[comparison guidance](compare.md) to select checks. For a requested page, use
[golf-pages](../../golf-pages/SKILL.md) for composition, visuals and delivery.

## Start with the question

- After the first frame, run the summary pass in [golf-review](../SKILL.md). Start further checks at
  the requested interface and affected parts. Do not turn a narrow question into an exhaustive
  review. Publish a checked revision report early if two revisions are involved; the stage adds its
  slider without page JavaScript. Do not wait for all findings.
- Read STEP import warnings. Check the identity of parts in both revisions rather than inferring it
  from names or boxes. Account for parts missing from a later partial export: carry their last known
  geometry into relevant fit checks, mark their status uncertain, and ask whether they are still
  used. An unchanged part can acquire a new interference with a changed neighbour.
- Measure only what the failure mode needs: a mating gap, wall, hole axis, edge distance, movement
  envelope or tool clearance. A valid solid or a clean assembly match does not prove fit or safety.

## Infer, then ask

- Infer product purpose, relevant loads/flows, likely material and process from the request and
  geometry. Check interfaces and likely missing mating parts. Separate observed geometry, a
  user-supplied constraint, an engineering inference and an unknown.
- Record assumptions that change a finding or proposed fix; do not make an assumption inventory for
  every feature in a narrow check. A material, process or fastener guess is not a specification. If
  a correction changes the conclusion, re-rank the findings.
- Ask a short question only where the answer changes a finding or proposed fix; keep working on
  other checks. Ask in **chat**, not in page forms. Show the feature in the viewer with the
  question: [ask with a script](../../golf-cad/reference/live-commands.md#3-ask-with-a-script).

## Findings and review

- Lead with failure and function, then manufacturing and cost. Say what changed, what is carried
  over, what matters and why. Use the user's revision labels. Describe the impact rather than
  presenting an isolated dimension as a finding.
- Identify the model version, method, assumptions and any estimate or uncertainty. A failed
  measurement or incomplete search means *unchecked*, not clear. Only a user-given or confirmed
  limit can determine pass/fail; guessed limits support comparisons, not verdicts.
- Check each finding against measurements, assumptions and relevant interfaces before posting. Do
  not call an unverified finding confirmed.
- For a requested page, publish the checked revision report early and post verified findings to the
  existing session page. Label mesh-region estimates, ignored regions and missing catalog sources.
  Rerun geometry only if the model or measurement changes. See
  [golf-pages](../../golf-pages/SKILL.md) for publishing and selection handling.

## Fixes and coverage

- Do not model or apply a fix unless asked. For a requested proposal, confirm constraints that
  affect it, check touched faces and mating interfaces, run the changed geometry and repeat the
  supporting measurements. State the trade-offs and what might get worse; do not change the user's
  CAD without permission.
- Write persistent tests for user-confirmed measurable constraints **only if the user wants the
  check kept**. Otherwise check the proposed change in this session and report the result; never
  turn a guessed threshold into a pass/fail test.
- Finish with what was checked, what the user supplied and what remains unmodelled, untested or
  uncertain.
