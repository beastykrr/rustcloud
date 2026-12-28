import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { api, errText } from '../api';
import { buildCommentThreads, initialReplyCount, isTrackAuthorComment, splitMentions } from '../comments';
import type { CommentNode } from '../comments';
import { formatDuration } from '../format';
import type { Comment, Track } from '../types';
import { Artwork } from './Artwork';

function merge(a: Comment[], b: Comment[]) {
  const seen=new Set<number>();
  return [...a,...b].filter(c=>!seen.has(c.id) && (seen.add(c.id),true));
}

export function useDiscussion(track: Track) {
  const [comments,setComments]=useState<Comment[]>([]);
  const [cursor,setCursor]=useState<string|null>(null);
  const [loading,setLoading]=useState(true);
  const [loadingMore,setLoadingMore]=useState(false);
  const [error,setError]=useState('');
  const [revision,setRevision]=useState(0);
  const [count,setCount]=useState(track.comment_count ?? 0);
  const [parent,setParent]=useState<Comment|null>(null);
  const [body,setBody]=useState('');
  const [posting,setPosting]=useState(false);
  const [formError,setFormError]=useState('');
  const input=useRef<HTMLInputElement>(null);
  const alive=useRef(true);
  const moreLock=useRef(false), postLock=useRef(false);
  const visited=useRef(new Set<string>());
  useEffect(()=>{alive.current=true;return ()=>{alive.current=false;};},[]);
  useEffect(()=>{
    let live=true;setLoading(true);setError('');
    api.getTrackComments(track.id,null).then(page=>{
      if (!live) return;
      setComments(prev=>merge(prev,page.comments));setCursor(page.next_href);
    }).catch(e=>{if(live)setError(errText(e));}).finally(()=>{if(live)setLoading(false);});
    return ()=>{live=false;};
  },[track.id,revision]);
  const more=async()=>{
    if(!cursor || moreLock.current || visited.current.has(cursor))return;
    moreLock.current=true;setLoadingMore(true);setError('');
    try {
      const page=await api.getTrackComments(track.id,cursor);
      if(!alive.current)return;
      visited.current.add(cursor);
      setComments(prev=>merge(prev,page.comments));
      setCursor(page.next_href && !visited.current.has(page.next_href) ? page.next_href : null);
    }catch(e){if(alive.current)setError(errText(e));}finally{moreLock.current=false;if(alive.current)setLoadingMore(false);}
  };
  const reply=(comment:Comment)=>{
    setBody(prev=>'@'+comment.username+' '+(parent && prev.startsWith('@'+parent.username+' ') ? prev.slice(parent.username.length+2) : prev));
    setParent(comment); input.current?.focus();
  };
  const cancelReply=()=>{if(parent)setBody(prev=>prev.startsWith('@'+parent.username+' ') ? prev.slice(parent.username.length+2) : prev);setParent(null);};
  const send=async(ts:number)=>{
    const text=body.trim(); if(!text || postLock.current)return;
    postLock.current=true;setPosting(true);setFormError('');
    try{
      const posted=await api.postTrackComment(track.id,text,Math.max(0,Math.round(ts)),parent?.id??null);
      if(!alive.current)return;
      setComments(prev=>merge([posted],prev));setCount(prev=>Math.max(prev, comments.length)+1);setBody('');setParent(null);
    }catch(e){if(alive.current)setFormError(errText(e));}finally{postLock.current=false;if(alive.current)setPosting(false);}
  };
  const retry=useCallback(()=>setRevision(v=>v+1),[]);
  return {comments,cursor,loading,loadingMore,error,count:Math.max(count,comments.length),parent,body,setBody,posting,formError,input,more,reply,cancelReply,send,retry};
}
type Discussion = ReturnType<typeof useDiscussion>;

export function CommentForm({d, connected, time}:{d:Discussion; connected:boolean; time:number}) {
  const submit=(e:FormEvent)=>{e.preventDefault();if(connected)void d.send(time);};
  return <div className="rp-comment-form-wrap">
    {d.parent && <div className="rp-reply-target">Ответ @{d.parent.username} <button type="button" onClick={d.cancelReply}>Отменить</button></div>}
    <form className="rp-comment-form" onSubmit={submit}>
      <label className="rp-input-time" htmlFor={'comment-draft'}>{formatDuration(time)}</label>
      <input id="comment-draft" ref={d.input} value={d.body} onChange={e=>d.setBody(e.target.value)} disabled={!connected || d.posting}
        aria-label="Комментарий на текущей секунде" placeholder={connected?'Оставить комментарий…':'Войдите по OAuth, чтобы комментировать'} maxLength={2000}/>
      {connected && <button type="submit" className="rp-link" disabled={!d.body.trim() || d.posting}>{d.posting?'Отправляем…':'Отправить'}</button>}
    </form>
    {d.formError && <p className="rp-state" role="alert">{d.formError}</p>}
  </div>;
}

function allReplies(node:CommentNode) {
  const result:CommentNode[]=[], stack=[...node.replies].reverse();
  while(stack.length){const next=stack.pop()!;result.push(next);for(let i=next.replies.length-1; i>=0;i--)stack.push(next.replies[i]);}
  return result;
}

export function DiscussionList({track,d,connected,seek}:{track:Track;d:Discussion;connected:boolean;seek:(ms:number)=>void}){
  const [sort,setSort]=useState('new');
  const [expanded,setExpanded]=useState<Set<number>>(()=>new Set());
  const threads=useMemo(()=>buildCommentThreads(d.comments).map(t=>({root:t.node,children:allReplies(t.node)})).sort((a,b)=>{
    if(sort==='time')return a.root.comment.timestamp_ms-b.root.comment.timestamp_ms;
    if(sort==='threads' && a.children.length!==b.children.length)return b.children.length-a.children.length;
    const dA=Date.parse(a.root.comment.created_at || '')||0,dB=Date.parse(b.root.comment.created_at || '')||0;
    return dB-dA || b.root.comment.id-a.root.comment.id;
  }),[d.comments,sort]);
  const render=(node:CommentNode)=>{
    const c=node.comment;
    return <article key={c.id} className="rp-comment">
      <Artwork url={c.avatar_url} size="large" className="rp-avatar" iconSize={13}/>
      <div className="rp-comment-main">
        {node.orphan && node.replyTo && <small>Ответ @{node.replyTo}</small>}
        <div className="rp-comment-head"><strong>{c.username}</strong>{isTrackAuthorComment(c,track.artist_id) && <span className="rp-author">Автор</span>}
          <button className="rp-time-link" onClick={()=>seek(c.timestamp_ms)} title="Перейти к моменту">{formatDuration(c.timestamp_ms)}</button></div>
        <p>{splitMentions(c.body).map((part,i)=>part.mention ? <b className="rp-mention" key={i}>{part.text}</b> : part.text)}</p>
        {connected && <button className="rp-reply-link" onClick={()=>d.reply(c)}>Ответить</button>}
      </div>
    </article>;
  };
  return <section className="rp-discussion" aria-label="Комментарии">
    <div className="rp-section-head"><h2>Комментарии <span className="rp-section-count">{d.count}</span></h2><select aria-label="Порядок комментариев" value={sort} onChange={e=>setSort(e.target.value)}>
      <option value="new">Новые</option><option value="time">По таймкоду</option><option value="threads">Сначала ветки</option></select></div>
    {d.loading && <p className="rp-state" role="status">Загружаем комментарии…</p>}
    {!d.loading && !d.error && !threads.length && <p className="rp-state">Комментариев пока нет.</p>}
    {threads.map(({root,children})=>{
      const open=expanded.has(root.comment.id), limit=initialReplyCount(children.length);
      return <div className="rp-thread" key={root.comment.id}>{render(root)}
        {children.length>0 && <div className="rp-thread-children rc-comment-branch">{(open?children:children.slice(0,limit)).map(render)}
          {children.length>limit && <button className="rp-link" aria-expanded={open} onClick={()=>setExpanded(p=>{const n=new Set(p);if(open)n.delete(root.comment.id);else n.add(root.comment.id);return n;})}>
            {open?'Свернуть ответы':'Ещё ответов: '+(children.length-limit)}</button>}</div>}</div>;
    })}
    {d.error && <p className="rp-state" role="alert">{d.error} {!d.cursor && <button className="rp-link" onClick={d.retry}>Повторить</button>}</p>}
    {d.cursor && <button className="btn" disabled={d.loadingMore} onClick={()=>void d.more()}>{d.loadingMore?'Загружаем…':'Ещё комментарии'}</button>}
  </section>;
}
