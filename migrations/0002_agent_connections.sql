-- When a token last came with a request, to within a minute. NULL: never.
ALTER TABLE agent_tokens ADD COLUMN last_used_at INTEGER;

-- Agents that worked before this was kept have connected already. What they last did stands for when they were
-- last seen; which of its tokens an agent used was not kept, so each one that worked then may be it.
UPDATE agent_tokens SET last_used_at = (
    SELECT max(e.created_at) FROM events e JOIN agents a ON a.workspace_id = e.workspace_id AND a.id = e.actor_id
    WHERE a.id = agent_tokens.agent_id AND e.actor_kind = 'agent' AND e.created_at >= agent_tokens.created_at
      AND (agent_tokens.revoked_at IS NULL OR e.created_at <= agent_tokens.revoked_at)
);

-- One-time codes that become a token of the agent. A row is deleted when its code is used.
CREATE TABLE agent_codes (
    -- SHA-256 of the code, which carries 128 random bits.
    code_hash  BLOB PRIMARY KEY,
    agent_id   TEXT NOT NULL REFERENCES agents (id),
    -- Who made it. The code is worth nothing once they may no longer create tokens.
    actor_kind TEXT NOT NULL CHECK (actor_kind IN ('user', 'agent')),
    actor_id   TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX agent_codes_by_agent ON agent_codes (agent_id);
