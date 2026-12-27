import type { Comment } from './types';

export interface CommentNode {
  comment: Comment;
  /** True when rendered as a reply (explicit parent id, `@mention`, or `self_reply`). */
  isReply: boolean;
  /** Handle/username this reply targets, without the leading `@`. */
  replyTo: string | null;
  replies: CommentNode[];
  /** Top-level reply whose parent is missing (deleted or on another page). */
  orphan: boolean;
  index: number;
}

export interface CommentThread {
  node: CommentNode;
}

const MENTION_RE = /^\s*@([A-Za-z0-9_][A-Za-z0-9_.-]*)/;
const MENTION_GLOBAL_RE = /(@[A-Za-z0-9_][A-Za-z0-9_.-]*)/g;

export function extractReplyHandle(body: string): string | null {
  const match = MENTION_RE.exec(body || '');
  return match ? match[1] : null;
}

export function normalizeReplyHandle(value: string | null | undefined): string | null {
  if (!value) return null;
  const trimmed = value.trim().replace(/^@+/, '');
  return trimmed.length > 0 ? trimmed : null;
}

/** True when the comment was written by the track owner (backend flag or author id match). */
export function isTrackAuthorComment(comment: Comment, trackArtistId?: number | null): boolean {
  if (comment.is_track_author) return true;
  return (
    trackArtistId !== null &&
    trackArtistId !== undefined &&
    comment.user_id !== null &&
    comment.user_id !== undefined &&
    comment.user_id === trackArtistId
  );
}

/** Split text into plain and `@mention` chunks for accent highlighting. */
export function splitMentions(body: string): { text: string; mention: boolean }[] {
  const out: { text: string; mention: boolean }[] = [];
  const source = body || '';
  let last = 0;
  MENTION_GLOBAL_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = MENTION_GLOBAL_RE.exec(source)) !== null) {
    if (match.index > last) out.push({ text: source.slice(last, match.index), mention: false });
    out.push({ text: match[0], mention: true });
    last = match.index + match[0].length;
  }
  if (last < source.length) out.push({ text: source.slice(last), mention: false });
  return out;
}

function createNode(comment: Comment, index: number): CommentNode {
  const mention = extractReplyHandle(comment.body);
  const replyTo = normalizeReplyHandle(comment.reply_to) ?? normalizeReplyHandle(mention);
  const hasParent = comment.parent_id !== null && comment.parent_id !== undefined;
  const isReply = Boolean(comment.is_reply || hasParent || replyTo);
  return {
    comment,
    isReply,
    replyTo,
    replies: [],
    orphan: false,
    index,
  };
}

function isAncestor(candidate: CommentNode, node: CommentNode, parentOf: Map<CommentNode, CommentNode>): boolean {
  let cursor: CommentNode | undefined = candidate;
  const guard = new Set<CommentNode>();
  while (cursor && !guard.has(cursor)) {
    if (cursor === node) return true;
    guard.add(cursor);
    cursor = parentOf.get(cursor);
  }
  return false;
}

function attach(parent: CommentNode, node: CommentNode, parentOf: Map<CommentNode, CommentNode>): void {
  parentOf.set(node, parent);
  parent.replies.push(node);
}

/**
 * Build a reply tree from SoundCloud's flat comment list.
 *
 * Primary grouping: `parent_id` when the parent exists in the loaded page.
 * Fallback (live API v2 returns no `parent_id`): leading `@handle` in the body is matched
 * against a root author, otherwise against a root within ±1500 ms of the reply timestamp.
 * Replies whose parent cannot be resolved stay at the top level flagged `orphan` so the UI can
 * render them with the `↪ Ответ @handle` style instead of as a root comment.
 */
export function buildCommentThreads(comments: Comment[]): CommentThread[] {
  const entries = comments.map((comment, index) => createNode(comment, index));
  const byId = new Map<number, CommentNode>();
  for (const node of entries) {
    if (!byId.has(node.comment.id)) byId.set(node.comment.id, node);
  }

  const parentOf = new Map<CommentNode, CommentNode>();
  const placed = new Set<CommentNode>();
  const roots: CommentNode[] = [];
  const topLevel: CommentNode[] = [];
  const rootCandidates = entries.filter((node) => !node.isReply);

  for (const node of entries) {
    if (placed.has(node)) continue;
    const parentId = node.comment.parent_id;
    if (parentId !== null && parentId !== undefined && parentId !== node.comment.id) {
      const parent = byId.get(parentId);
      if (parent && !isAncestor(parent, node, parentOf)) {
        attach(parent, node, parentOf);
        placed.add(node);
        continue;
      }
    }

    if (node.isReply) {
      let candidate: CommentNode | null = null;
      if (node.replyTo) {
        const handle = node.replyTo.toLowerCase();
        candidate =
          rootCandidates.find(
            (root) =>
              root !== node &&
              root.comment.username.toLowerCase() === handle &&
              !isAncestor(root, node, parentOf),
          ) ?? null;
      }
      if (!candidate) {
        const near = (root: CommentNode) =>
          root !== node &&
          !root.isReply &&
          Math.abs(root.comment.timestamp_ms - node.comment.timestamp_ms) <= 1500 &&
          !isAncestor(root, node, parentOf);
        const earlier = rootCandidates
          .filter((root) => root.index < node.index && near(root))
          .sort(
            (a, b) =>
              Math.abs(a.comment.timestamp_ms - node.comment.timestamp_ms) -
              Math.abs(b.comment.timestamp_ms - node.comment.timestamp_ms),
          )[0];
        const any = rootCandidates
          .filter(near)
          .sort(
            (a, b) =>
              Math.abs(a.comment.timestamp_ms - node.comment.timestamp_ms) -
              Math.abs(b.comment.timestamp_ms - node.comment.timestamp_ms),
          )[0];
        candidate = earlier ?? any ?? null;
      }
      if (candidate) {
        attach(candidate, node, parentOf);
        placed.add(node);
        continue;
      }
      node.orphan = true;
      placed.add(node);
      topLevel.push(node);
      continue;
    }

    placed.add(node);
    roots.push(node);
    topLevel.push(node);
  }

  return topLevel.map((node) => ({ node }));
}

/** Number of replies initially shown for a thread before «Показать ещё N ответов». */
export function initialReplyCount(total: number): number {
  return total > 3 ? 2 : total;
}
