# Issue tracker

Issues and PRDs live as GitHub issues. Use `gh` inside the clone; it infers the repo from `git remote`.

Read issues with `gh issue view <n> --json number,title,state,body,comments` or `gh api repos/{owner}/{repo}/issues/<n>`. Plain `gh issue view <n>` fails due to GitHub Projects (classic) GraphQL deprecation.

When a skill says "publish to the issue tracker", create a GitHub issue.
