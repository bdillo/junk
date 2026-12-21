---
name: deslop
description:
  Revise prose and code for clarity and concision. Use when asked to deslop a
  draft or code.
---

# Deslop

Make the work easy to understand on the first pass. Leave what already works
alone.

## Prose

Match the intended audience and tone. Preserve any distinctive voice, along with
the meaning and level of certainty. Don't add facts.

- Lead with the point. Cut warm-up, repeated ideas, empty transitions, and
  summaries that add nothing.
- Prefer plain, specific words. Say who did what when it matters. Keep technical
  terms that are more precise than their alternatives.
- Be concise without cramming. Cut words before cutting useful context. Split a
  sentence if shortening it makes the reader work harder.
- Drop formulaic moves like “it's worth noting,” forced “not X but Y” contrasts,
  and rhetorical questions that only set up the next sentence. Use headings and
  bullets when they help the reader navigate.
- Avoid bold lead-in labels on bullets (`- **Label:** ...`). Let the sentence
  carry the point, or use a heading when a section genuinely needs a title.
- Don't use em dashes or semicolons in revised prose. Use a period, a comma, or
  a simpler sentence. Leave direct quotes intact. These rules don't apply to
  code syntax.

Reread once for clarity, unintended changes in meaning, and anything else you
can cut. For prose-only requests, return just the revised text unless asked to
explain the edits.

## Code

- Match the surrounding style. Use clear names and straightforward control flow.
  Prefer code a reader can follow over fewer lines.
- Remove abstractions that add indirection without hiding complexity. Keep
  comments that explain why. Cut comments that just narrate the code.
- Keep changes focused and preserve observable behavior, including errors and
  logs. Flag proposed behavior changes separately. Run relevant tests when
  available.
