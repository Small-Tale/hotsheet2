use crate::github_webhooks::DeliveryState;

#[test]
fn hs2_j3n1tr_revisions_advance_by_instant_then_by_note_change() {
    let deliveries = DeliveryState::default();
    let issue = "jira-synthetic:SYN-1";
    assert!(deliveries.advance_revision(issue, "0002", "notes-a"));
    // A replayed or stale re-read emits nothing.
    assert!(!deliveries.advance_revision(issue, "0002", "notes-a"));
    assert!(!deliveries.advance_revision(issue, "0001", "notes-b"));
    // A comment edit that leaves the issue time alone still counts.
    assert!(deliveries.advance_revision(issue, "0002", "notes-b"));
    assert!(deliveries.advance_revision(issue, "0003", "notes-b"));
    // Revisions are scoped by qualified issue.
    assert!(deliveries.advance_revision("gitlab-synthetic:1", "0001", "notes-a"));
}
