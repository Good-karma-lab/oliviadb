<!-- SPDX-License-Identifier: Apache-2.0 -->
# Runbooks

A runbook is a procedure you follow when something has to be done, or has gone wrong: what
to check first, the exact commands in order, how to see that each step worked, and what to
do when it did not. These eight cover the life of an OliviaDB server, from the first
installation to the incident at three in the morning.

They add the procedure to the reference pages and do not repeat them. Where a page already
explains a setting (the container image, the network API, [operations](../operations.md)),
the runbook links to it and says only what to do with it.

<figure class="olv-diagram" markdown>

--8<-- "docs/assets/diagrams/runbooks.svg"

<figcaption>The eight runbooks, in the order a new installation needs them</figcaption>
</figure>

## How each runbook is laid out

Every runbook has the same parts, so that you can find the one you need under pressure:

| Part | What it tells you |
|---|---|
| **When to use it** | the situation, so you know you are on the right page |
| **Prerequisites** | what must be true and what you must have in hand before step 1 |
| **Basics** | in a few lines, what the thing is and how it works, for a reader who is new to it |
| **Steps** | numbered, each explained, with the exact commands and configuration, and how to verify it. Every major step ends with an **Ask your agent** box: the same step as an instruction for a coding agent, with how it must verify the result |
| **What can go wrong** | the failures that are known, with the message you will see and the way out |
| **Ask your agent** | the whole procedure as one instruction for a coding agent with the `oliviadb-operate` skill (at the end of the page), beside the box of each step |

Every major step ends with an **Ask your agent** box: the same step as an instruction to paste to a
coding agent with the `oliviadb-operate` skill (see [skills](../skills.md)), which does it and
checks the result. The guide above the box says what the step does and why, so that you can read,
approve and verify what the agent did.

## Which runbook

| Situation | Runbook |
|---|---|
| A new server, or a new machine | [1. Install and first production setup](install.md) |
| Protect the data, or move it to another machine | [2. Backup and restore](backup-restore.md) |
| Undo a bad batch or a bad deletion | [3. Point-in-time recovery](pitr.md) |
| Keep serving when a machine fails (Enterprise) | [4. High availability](high-availability.md) |
| Know that it is healthy, and be told when it is not | [5. Monitoring and alerting](monitoring.md) |
| Something is wrong now | [6. Incident playbooks](incidents.md) |
| Review a production setup | [7. Security hardening](hardening.md) |
| It is too slow, or too big | [8. Capacity and tuning](capacity.md) |

## What is run in CI, and what is not

The commands in the blocks marked as examples on these pages are run by
`tools/docs-snippets.py` (the groups `guide-rb-install`, `guide-rb-backup`, `guide-rb-pitr`, `guide-rb-monitor`, `guide-rb-incident`,
`guide-rb-hardening` and `guide-rb-capacity`), in a
temporary directory with a server on `127.0.0.1`, so that what you read is what ran. Steps
that need a second machine, a container runtime, a service manager, a certificate authority
or the Enterprise edition are shown without a test, and each page says which they are.

The pages state what is **not** built, with the issue where there is one. A procedure that
works around a missing feature says so, and a feature that is planned is never described as
working.

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-operate skill, read docs/runbooks/index.md and tell me which runbooks
    apply to our deployment (single server or Enterprise pair, container or binary). For each,
    check whether we have done its "Prerequisites", and list what is missing. Change nothing.
    ```
