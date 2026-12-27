# Note to maintainers: vault `propose_admin` event (issue #26)

On current main, `propose_admin` already publishes the proposer: the event is
`topics = (EVENT_ADMIN_PROPOSED, current_admin)`, `data = (new_admin, expires_at)`.
An off-chain monitor therefore gets proposer, proposed address and expiry from the event alone,
so the issue's goal is met and no code change was made (changing the layout would break
existing consumers, and PR #314 is also editing the topic symbol names). The issue can be closed.
