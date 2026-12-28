import { test } from 'node:test';
import assert from 'node:assert/strict';
import { INITIAL_NAV, back, forward, navigateTo, sameView } from '../src/navigation.ts';
import type { AppView, Track } from '../src/types.ts';

const track = (id: number): Track => ({
  id, title: 'Fixture ' + id, artist: 'Example', artist_id: 4, artwork_url: null, avatar_url: null,
  duration_ms: 1000, permalink_url: '', genre: null, description: null, playback_count: null,
  likes_count: null, created_at: null, streamable: false, access: 'unavailable',
  waveform_url: null, label_name: null, explicit: false,
});

test('track, artist and collection navigation returns the original view and preserves forward history', () => {
  const a = navigateTo(INITIAL_NAV, { name: 'track', track: track(3) });
  const b = navigateTo(a, { name: 'artist', id: 4 });
  const c = navigateTo(b, { name: 'playlist', id: 5 });
  assert.deepEqual(back(c).view, b.view);
  assert.deepEqual(back(back(c)).view, a.view);
  assert.deepEqual(forward(forward(back(back(c)))), c);
  const fork = navigateTo(back(c), { name: 'equalizer' });
  assert.deepEqual(fork.forward, []);
  assert.equal(forward(fork), fork);
  assert.equal(back(INITIAL_NAV), INITIAL_NAV);
});

test('selecting the same resource does not grow history; track, artist, collection and query ids matter', () => {
  const first = navigateTo(INITIAL_NAV, { name: 'track', track: track(3) });
  assert.equal(navigateTo(first, { name: 'track', track: { ...track(3), title: 'Refreshed' } }), first);
  const pairs: [AppView, AppView][] = [
    [first.view, { name: 'track', track: track(4) }],
    [{ name: 'artist', id: 3 }, { name: 'artist', id: 4 }],
    [{ name: 'playlist', id: 3 }, { name: 'playlist', id: 4 }],
    [{ name: 'search', query: 'a' }, { name: 'search', query: 'b' }],
    [{ name: 'equalizer' }, { name: 'settings' }],
  ];
  for (const [a, b] of pairs) assert.equal(sameView(a, b), false);
});

test('detail navigation bounds retained history to the 30 most recent views', () => {
  let state = INITIAL_NAV;
  for (let id = 0; id < 100; id++) state = navigateTo(state, { name: 'artist', id });
  assert.equal(state.back.length, 30);
  for (let id = 98; id >= 69; id--) {
    state = back(state);
    assert.deepEqual(state.view, { name: 'artist', id });
  }
  assert.equal(back(state), state);
});
