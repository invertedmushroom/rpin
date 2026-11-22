---
name: verified-docs
description: Write and verify reader-facing project documentation in Markdown. Use for READMEs, onboarding and usage guides, feature walkthroughs, and release notes.
whenToUse: Creating or updating reader-facing project documentation.
---

# Verified Docs

Start with the reader's task and the [Rootpin documentation index](../../../README.md#documentation).
When a fact changes, edit its owning page in the same change. If that edit
answers the reader's question, it is enough.

## Feature guides

Open with a question the reader can recognize. Follow one concrete example
from the triggering action to the observable result. Explain who makes the
decision or owns the state at the point where it matters. Show how the outcome
changes at a surprising boundary, such as a retry after a partial write.
Link to the contract, implementation, or test the reader can inspect next.

Use an inline Mermaid diagram when seeing the order of events or the handoff
between participants makes the example easier to follow. Stop when the reader
can use the example to predict what happens in a related case.

## READMEs and release notes

Organize a README around getting to a first working result. Give the project's
purpose, setup and configuration, then show how to verify the result and where
to look if it fails. For release notes, describe the user-visible change and
point to the test or command that demonstrates it.

## Verification

Check concrete claims against the current repository. Use the
[authoring reference](references/authoring.md) for the appropriate check.
If a claim cannot be verified, qualify it where the reader encounters it or omit it.
