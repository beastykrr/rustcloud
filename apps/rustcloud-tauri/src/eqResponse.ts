// Small-signal magnitude of the same 10 cascaded peaking biquads as rc-audio.
// The plot is a filter-design preview at 48 kHz, before the nonlinear limiter.
export const EQ_CENTERS = [31,62,125,250,500,1000,2000,4000,8000,16000] as const;
const RATE = 48000, Q = 1.41;
export const boundGain = (gain:number) => Number.isFinite(gain) ? Math.max(-12,Math.min(12,gain)) : 0;
export function frequencyResponse(gains:readonly number[],preamp:number,enabled:boolean,count=181) {
  const filters = EQ_CENTERS.map((f,i) => {
    const gain = boundGain(gains[i] ?? 0);
    if (!gain || !enabled) return null;
    const w = 2*Math.PI*f/RATE, a = 10**(gain/40), alpha = Math.sin(w)/(2*Q);
    return [1+alpha*a,-2*Math.cos(w),1-alpha*a,1+alpha/a,1-alpha/a];
  });
  return Array.from({length:count},(_,i) => {
    const f = 20*1000**(i/(count-1)), w = 2*Math.PI*f/RATE;
    const c = Math.cos(w), s = Math.sin(w), c2 = Math.cos(2*w), s2 = Math.sin(2*w);
    let db = enabled ? boundGain(preamp) : 0;
    for(const biquad of filters) {
      if (!biquad) continue;
      const [b0,k,b2,a0,a2]=biquad;
      const nr=b0+k*c+b2*c2, ni=k*s+b2*s2, dr=a0+k*c+a2*c2, di=k*s+a2*s2;
      db += 10*Math.log10(Math.max(1e-18,(nr*nr+ni*ni)/(dr*dr+di*di)));
    }
    return {f,db};
  });
}
