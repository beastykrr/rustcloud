import type { AppView } from './types';

export interface NavState {
  view: AppView;
  back: AppView[];
  forward: AppView[];
}

export const INITIAL_NAV: NavState = { view: { name: 'library' }, back: [], forward: [] };

export function sameView(a: AppView, b: AppView): boolean {
  if (a.name !== b.name) return false;
  if (a.name === 'playlist' && b.name === 'playlist') return a.id === b.id;
  if (a.name === 'track' && b.name === 'track') return a.track.id === b.track.id;
  if (a.name === 'artist' && b.name === 'artist') return a.id === b.id;
  if (a.name === 'search' && b.name === 'search') return a.query === b.query;
  return true;
}


export function navigateTo(state: NavState, next: AppView): NavState {
  if (sameView(state.view, next)) return state;
  return {view: next, back: [...state.back.slice(-29), state.view], forward: []};
}
export function back(state: NavState): NavState {
  if (!state.back.length) return state;
  return {view: state.back[state.back.length - 1], back: state.back.slice(0, -1), forward: [state.view, ...state.forward]};
}
export function forward(state: NavState): NavState {
  if (!state.forward.length) return state;
  return {view: state.forward[0], back: [...state.back, state.view], forward: state.forward.slice(1)};
}
