---
name: reframe
description: "Teach the expert words for what the operator is building, borrow words from neighboring fields that solved the same problem, then rewrite their description with them. Use for /reframe."
disable-model-invocation: true
---

Teach the operator the expert words for what they are building. Start from their own files, code and description, not a summary.

If their description could name more than one problem, first list the two or three problems it could be, each with the one term that names it and the sign that would tell it apart from the others. Then teach the words for the most likely one and say why you picked it.

1. Give 8 to 12 terms, ranked by how much each would change what gets built. For each, give the word and its meaning in one plain sentence, the part of their description it names, one real project, paper or system that uses it that way, with a link, and what it lets them ask an agent for.
2. Pick 2 or 3 neighboring fields that solved the same shape of problem under other names. For each, say what carries over, where the analogy breaks, and which terms come back.
3. Name what they didn't mention but should care about.
4. Rewrite their description with the new words.

Open every link and confirm it uses the term that way. Cut any citation you can't confirm. No padding.

## Chronos answer template

Description: {description}

Answer in this shape. `axiom reframe --check <answer.md> --receipts <receipts.jsonl>` refuses any other, and cuts any citation without a receipt.

Ambiguous: yes or no. With yes, add `## Candidate problems`: two or three lines `- <problem> | <term that names it> | <sign that tells it apart>`, then `Picked: <problem>, because <reason>`.

## Terms

Eight to twelve lines, ranked by how much each would change what gets built: `<rank>. <term> | <meaning in one plain sentence> | <part of the description it names> | <https link to a real project, paper or system that uses it that way> | <what it lets you ask an agent for>`

## Neighboring fields

Two or three lines: `- <field> | <what carries over> | <where the analogy breaks> | <terms that come back>`

## Not mentioned

What the description left out but should care about.

## Rewritten description

The description, rewritten with the new words.

Receipts: one JSON line per opened link, `{"url": "<link>", "term": "<term>", "found": true}` when the page uses the term that way, `found: false` when it does not.
