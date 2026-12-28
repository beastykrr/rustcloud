import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  buildCommentThreads,
  extractReplyHandle,
  isTrackAuthorComment,
  splitMentions,
} from '../src/comments.ts';
import type { Comment } from '../src/types.ts';

function makeComment(overrides: Partial<Comment> & { id: number; username: string }): Comment {
  return {
    id: overrides.id,
    body: overrides.body ?? 'text',
    timestamp_ms: overrides.timestamp_ms ?? 1000,
    created_at: null,
    username: overrides.username,
    avatar_url: null,
    user_id: overrides.user_id ?? null,
    is_track_author: overrides.is_track_author ?? false,
    parent_id: overrides.parent_id ?? null,
    is_reply: overrides.is_reply ?? false,
    reply_to: overrides.reply_to ?? null,
  };
}

test('root + explicit parent_id reply nests under parent', () => {
  const root = makeComment({ id: 1, username: 'alice', timestamp_ms: 1000 });
  const reply = makeComment({
    id: 2,
    username: 'bob',
    timestamp_ms: 2000,
    parent_id: 1,
    is_reply: true,
  });
  const threads = buildCommentThreads([root, reply]);
  assert.equal(threads.length, 1);
  assert.equal(threads[0].node.comment.id, 1);
  assert.equal(threads[0].node.replies.length, 1);
  assert.equal(threads[0].node.replies[0].comment.id, 2);
  assert.equal(threads[0].node.orphan, false);
});

test('reply without parent_id but with @mention attaches to matching root author', () => {
  const root = makeComment({ id: 10, username: 'alice', timestamp_ms: 5000 });
  const other = makeComment({ id: 11, username: 'carol', timestamp_ms: 90000 });
  const reply = makeComment({
    id: 12,
    username: 'bob',
    body: '@alice: love this part',
    timestamp_ms: 95000,
    is_reply: true,
    reply_to: 'alice',
  });
  const threads = buildCommentThreads([root, other, reply]);
  assert.equal(threads.length, 2);
  assert.equal(threads[0].node.comment.id, 10);
  assert.deepEqual(
    threads[0].node.replies.map((r) => r.comment.id),
    [12],
  );
  assert.equal(threads[1].node.replies.length, 0);
  assert.equal(threads[0].node.replies[0].replyTo, 'alice');
});

test('reply with unknown @handle falls back to root within 1500 ms', () => {
  const root = makeComment({ id: 20, username: 'dave', timestamp_ms: 30000 });
  const reply = makeComment({
    id: 21,
    username: 'erin',
    body: '@somebody: same moment',
    timestamp_ms: 31200,
    is_reply: true,
    reply_to: 'somebody',
  });
  const threads = buildCommentThreads([root, reply]);
  assert.equal(threads.length, 1);
  assert.equal(threads[0].node.replies.length, 1);
  assert.equal(threads[0].node.replies[0].comment.id, 21);
});

test('orphan reply remains top-level and is flagged for reply styling', () => {
  const root = makeComment({ id: 30, username: 'frank', timestamp_ms: 1000 });
  const orphan = makeComment({
    id: 31,
    username: 'grace',
    body: '@ghost: reply to deleted',
    timestamp_ms: 90000,
    parent_id: 999,
    is_reply: true,
    reply_to: 'ghost',
  });
  const threads = buildCommentThreads([root, orphan]);
  assert.equal(threads.length, 2);
  const orphanNode = threads[1].node;
  assert.equal(orphanNode.comment.id, 31);
  assert.equal(orphanNode.orphan, true);
  assert.equal(orphanNode.isReply, true);
  assert.equal(orphanNode.replyTo, 'ghost');
});

test('track author badge detects backend flag and artist id match', () => {
  const flagged = makeComment({ id: 40, username: 'owner', is_track_author: true });
  assert.equal(isTrackAuthorComment(flagged, null), true);

  const byId = makeComment({ id: 41, username: 'owner', user_id: 777 });
  assert.equal(isTrackAuthorComment(byId, 777), true);
  assert.equal(isTrackAuthorComment(byId, 778), false);

  const listener = makeComment({ id: 42, username: 'fan', user_id: 999 });
  assert.equal(isTrackAuthorComment(listener, 777), false);
});

test('mention helpers extract handles and split text for highlighting', () => {
  assert.equal(extractReplyHandle('@alice: hi'), 'alice');
  assert.equal(extractReplyHandle('@bob-1 hello'), 'bob-1');
  assert.equal(extractReplyHandle('plain text'), null);
  const parts = splitMentions('hey @alice-2: check @bob');
  assert.deepEqual(
    parts.map((p) => [p.text, p.mention]),
    [
      ['hey ', false],
      ['@alice-2', true],
      [': check ', false],
      ['@bob', true],
    ],
  );
});

test('indexed threading handles thousands of comments while preserving earlier-root preference', () => {
  const rows: Comment[] = [];
  for (let i = 0; i < 1200; i++) {
    rows.push(makeComment({ id: 2*i+1, username: "root" + i, timestamp_ms: i * 3000 }));
    rows.push(makeComment({ id: 2*i+2, username: "reply", is_reply: true, timestamp_ms: i * 3000 + 1500 }));
  }
  const result = buildCommentThreads(rows);
  assert.equal(result.length, 1200);
  for (let i = 0; i < result.length; i++) assert.deepEqual(result[i].node.replies.map(r => r.comment.id), [2*i+2]);
});

test('nearest-timestamp index falls back to a future root and detects explicit cycles', () => {
  const rows = [
    makeComment({id: 11, username: 'x', timestamp_ms: 8000, is_reply: true}),
    makeComment({id: 12, username: 'later', timestamp_ms: 8020}),
    makeComment({id: 13, username: 'a', parent_id: 14, timestamp_ms: 20000}),
    makeComment({id: 14, username: 'b', parent_id: 13, timestamp_ms: 20000}),
  ];
  const result = buildCommentThreads(rows);
  assert.deepEqual(result.map(r => [r.node.comment.id, r.node.replies[0].comment.id]), [[12,11], [14,13]]);
});
