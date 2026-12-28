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

// Root timestamps are immutable. A Fenwick tree over their sorted coordinates
// selects the closest predecessor/successor already encountered in input order.
function timeIndex(roots: CommentNode[]) {
  const at = new Map<number, CommentNode>();
  for (const root of roots) if (!at.has(root.comment.timestamp_ms)) at.set(root.comment.timestamp_ms, root);
  const times = [...at.keys()].sort((a, b) => a - b);
  const coord = new Map(times.map((value, i) => [value, i]));
  const seen = new Set<number>();
  const tree = new Int32Array(times.length + 1);
  function insert(root: CommentNode) {
    const time = root.comment.timestamp_ms;
    if (seen.has(time)) return;
    seen.add(time);
    for (let i = coord.get(time)! + 1; i < tree.length; i += i & -i) tree[i]++;
  }
  function select(rank: number): number {
    let pos = 0;
    for (let bit = 2 ** Math.floor(Math.log2(Math.max(1, times.length))); bit >= 1; bit = Math.floor(bit / 2)) {
      const next = pos + bit;
      if (next < tree.length && tree[next] < rank) { rank -= tree[next]; pos = next; }
    }
    return pos;
  }
  function nearest(time: number): CommentNode | undefined {
    let lo = 0, hi = times.length;
    while (lo < hi) { const mid = (lo + hi) >>> 1; if (times[mid] < time) lo = mid + 1; else hi = mid; }
    function best(left: number, right: number): CommentNode | undefined {
      const a = at.get(times[left]), b = at.get(times[right]);
      const da = a ? Math.abs(a.comment.timestamp_ms - time) : Infinity;
      const db = b ? Math.abs(b.comment.timestamp_ms - time) : Infinity;
      if (Math.min(da, db) > 1500) return undefined;
      return da < db || (da === db && a!.index < b!.index) ? a : b;
    }
    let before = 0;
    for (let i = lo; i > 0; i -= i & -i) before += tree[i];
    const earlier = best(before ? select(before) : -1, before < seen.size ? select(before + 1) : -1);
    return earlier ?? best(lo - 1, lo);
  }
  return { insert, nearest };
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

  const roots = entries.filter(node => !node.isReply);
  const byHandle = new Map<string, CommentNode[]>();
  for (const root of roots) {
    const handle = root.comment.username.toLowerCase();
    const list = byHandle.get(handle);
    if (list) list.push(root); else byHandle.set(handle, [root]);
  }
  const times = timeIndex(roots);
  const topLevel: CommentNode[] = [];
  // Accepted edges form a forest with at most one parent per node. Component
  // membership detects cycles even for long forward-reference chains.
  const parents = entries.map((_, i) => i);
  const sizes = entries.map(() => 1);
  function find(i: number): number {
    while (parents[i] !== i) { parents[i] = parents[parents[i]]; i = parents[i]; }
    return i;
  }
  function link(node: CommentNode, parent?: CommentNode): boolean {
    if (!parent) return false;
    let a = find(node.index), b = find(parent.index);
    if (a === b) return false;
    if (sizes[a] < sizes[b]) [a, b] = [b, a];
    parents[b] = a;
    sizes[a] += sizes[b];
    parent.replies.push(node);
    return true;
  }
  for (const node of entries) {
    if (!node.isReply) { times.insert(node); topLevel.push(node); continue; }
    const parentId = node.comment.parent_id;
    if (parentId != null && parentId !== node.comment.id && link(node, byId.get(parentId))) continue;
    const named = node.replyTo ? byHandle.get(node.replyTo.toLowerCase())?.[0] : undefined;
    if (link(node, named) || link(node, times.nearest(node.comment.timestamp_ms))) continue;
    node.orphan = true;
    topLevel.push(node);
  }
  return topLevel.map((node) => ({ node }));
}

/** Number of replies initially shown for a thread before «Показать ещё N ответов». */
export function initialReplyCount(total: number): number {
  return total > 3 ? 2 : total;
}
