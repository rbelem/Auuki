# Issue tracker: GitHub

Issues and specs for this repo live as GitHub issues on the fork **`rbelem/Auuki`**. Use the `gh` CLI for all operations.

> **Target repo is `rbelem/Auuki`, not `origin`.** In this checkout `origin` points at the upstream `dvmarinoff/Auuki`; `rbelem` is the user's fork where work is tracked. Before any write (`gh issue create`, `gh issue edit`, `gh label create`, sub-issue/dependency commands), confirm the target with `gh repo view --repo rbelem/Auuki --json nameWithOwner` and pass `--repo rbelem/Auuki` explicitly. Never file into `dvmarinoff/Auuki` (upstream).

Always pass `--repo rbelem/Auuki` on issue/PR commands that accept it. `gh` infers the repo from the working directory otherwise, which would resolve to upstream here.

## Conventions

- **Create an issue**: `gh issue create --repo rbelem/Auuki --title "..." --body "..."` (prints the new issue URL; `gh issue create` has no `--json` flag — parse the number from the URL). Use a heredoc for multi-line bodies.
- **Read an issue**: `gh issue view --repo rbelem/Auuki <number> --json number,title,body,labels,comments`.
- **List issues**: `gh issue list --repo rbelem/Auuki --state open --json number,title,body,labels,comments --jq '[.[] | {number, title, body, labels: [.labels[].name], comments: [.comments[].body]}]'` with appropriate `--label` and `--state` filters.
- **Make an issue a sub-issue of a parent**: `gh issue create --repo rbelem/Auuki --parent <parent> ...`, or `gh issue edit --repo rbelem/Auuki <parent> --add-sub-issue <child>` afterwards (`gh` 2.94+). Older `gh`: `gh api --method POST repos/<owner>/<repo>/issues/<parent>/sub_issues -F sub_issue_id=<child-db-id>` (database id, as in **Blocking** below). Without sub-issues, put `Part of #<parent>` at the top of the child body.
- **Blocking**: GitHub's **native issue dependencies**, the canonical, UI-visible representation. Add an edge with `gh issue create --repo rbelem/Auuki --blocked-by <n>,<n> ...` or `gh issue edit --repo rbelem/Auuki <child> --add-blocked-by <blocker>` (`gh` 2.94+). Older `gh`: `gh api --method POST repos/<owner>/<repo>/issues/<child>/dependencies/blocked_by -F issue_id=<blocker-db-id>`, where `<blocker-db-id>` is the blocker's numeric **database id** (`gh api repos/<owner>/<repo>/issues/<n> --jq .id`, _not_ the `#number` or `node_id`). Where dependencies aren't available, fall back to a `Blocked by: #<n>, #<n>` line at the top of the child body. A ticket is unblocked when every blocker is closed.
- **Count open blockers**: `gh api repos/<owner>/<repo>/issues/<n> --jq .issue_dependencies_summary.blocked_by` (open blockers only; 0 means startable). `gh issue view --repo rbelem/Auuki <n> --json blockedBy` also lists closed blockers, so filter it: `--jq '[.blockedBy.nodes[] | select(.state == "OPEN")] | length'`.
- **Comment on an issue**: `gh issue comment --repo rbelem/Auuki <number> --body "..."`
- **Apply / remove labels**: `gh issue edit --repo rbelem/Auuki <number> --add-label "..."` / `--remove-label "..."`
- **Close**: post the explanation with `gh issue comment --repo rbelem/Auuki <number> --body "..."`, then `gh issue close --repo rbelem/Auuki <number>`. On an already-closed issue, `gh issue close --comment` drops the comment and still exits 0.

Do not rely on `gh`'s implicit repo detection here: it resolves to upstream `dvmarinoff/Auuki`. Pass `--repo rbelem/Auuki` or use a fully qualified reference.

File issues only into the user's own repo. Never file into `mattpocock/skills` (the repo these skills come from) unless the user owns it. In a fork, `gh` can default to the upstream parent, so before the first `gh issue create` of a session, check the target with `gh repo view --repo rbelem/Auuki --json nameWithOwner`. It must print `rbelem/Auuki`.

## Pull requests as a triage surface

**PRs as a request surface: no.** _(Set to `yes` if this repo treats external PRs as feature requests; `/triage` reads this flag.)_

When set to `yes`, PRs run through the same labels and states as issues, using the `gh pr` equivalents:

- **Read a PR**: `gh pr view --repo rbelem/Auuki <number>`, then `gh pr view --repo rbelem/Auuki <number> --comments` (off a TTY, `--comments` prints only the comments, not the body), and `gh pr diff --repo rbelem/Auuki <number>` for the diff.
- **List external PRs for triage**: `gh api --paginate 'repos/{owner}/{repo}/pulls?state=open' --jq '.[] | select(.author_association | IN("OWNER","MEMBER","COLLABORATOR") | not) | {number, title, author: .user.login, author_association, labels: [.labels[].name]}'`.
- **Comment / label / close**: `gh pr comment --repo rbelem/Auuki`, `gh pr edit --repo rbelem/Auuki --add-label`/`--remove-label`, `gh pr close --repo rbelem/Auuki`.

GitHub shares one number space across issues and PRs, so a bare `#42` may be either: resolve with `gh pr view --repo rbelem/Auuki 42` and fall back to `gh issue view --repo rbelem/Auuki 42`.

## When a skill says "publish to the issue tracker"

Create a GitHub issue.

## When a skill says "fetch the relevant ticket"

Read it as in **Read an issue** above.

## Wayfinding operations

Used by `/wayfinder`. The **map** is a single issue with **child** issues as tickets.

- **Map**: a single issue labelled `wayfinder:map`, holding the Notes / Decisions-so-far / Fog body. `gh issue create --repo rbelem/Auuki --label wayfinder:map`.
- **Child ticket**: an issue linked to the map as a GitHub sub-issue (see **Make an issue a sub-issue of a parent**). Where sub-issues aren't enabled, add the child to a task list in the map body and put `Part of #<map>` at the top of the child body. Labels: `wayfinder:<type>` (`research`/`prototype`/`grilling`/`task`). Once claimed, the ticket is assigned to the driving dev.
- **Blocking**: see **Blocking** under Conventions.
- **Frontier query**: list the map's open children (`gh issue list --repo rbelem/Auuki --state open`, scoped to the map's sub-issues / task list), drop any with an open blocker (see **Count open blockers**, or an open issue in the `Blocked by` line) or an assignee; first in map order wins.
- **Claim**: `gh issue edit --repo rbelem/Auuki <n> --add-assignee @me`, the session's first write.
- **Resolve**: `gh issue comment --repo rbelem/Auuki <n> --body "<answer>"`, then `gh issue close --repo rbelem/Auuki <n>`, then append a context pointer (gist + link) to the map's Decisions-so-far.
