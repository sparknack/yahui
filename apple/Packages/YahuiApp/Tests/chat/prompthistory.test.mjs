// Constructed conversations only. Real keyboard events through Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, skip, skipWebKit} from './pagekit.mjs';
const SEND = {mode:'send', canSend:true, sendReason:null};
const user = (id, text, extra = {}) => ({id, kind:'user_message', position:String(Number(id.slice(1))*256), revision:'1', turn_id:'t1', blocks:[{type:'text',body:{text}}], ...extra});
async function setup(engine, items = [user('u1','First prompt'),user('u2','Second prompt')]) {
  const t = await openPage({engine, width:800});
  t.show = async (items, key='m/conversation-a', draft='') => {
    await t.page.evaluate(({items,key,draft,comp})=>{
      yahuiChat.setMeta({agentName:'Example Agent', agentKind:'example', machine:'m'});
      yahuiChat.reset({draftKey:key,draft});
      yahuiChat.apply({header:{turns:[{id:'t1',position:'1',revision:'1',state:'ended',outcome:'completed'}],info:{},live:null,capabilities:{available:['prompt.submit'],unavailable:{}},has_more:false},upserts:items});
      yahuiChat.setComposer(comp);
    },{items,key,draft,comp:SEND});
    await t.frame();
  };
  await t.show(items);
  t.input = t.page.locator('#composer-input');
  await t.input.focus();
  t.value = () => t.input.inputValue();
  t.caret = n => t.input.evaluate((el,n)=>el.setSelectionRange(n,n),n);
  return t;
}
for(const engine of ['chromium','webkit']) {
  const opt={skip:engine==='webkit'?skipWebKit:skip};
  test(`${engine}: prompt history order, bounds, restore and explicit send`,opt,async()=>{
    const t=await setup(engine);
    try {
      await t.input.press('ArrowUp');assert.equal(await t.value(),'Second prompt');
      await t.input.press('ArrowUp');assert.equal(await t.value(),'First prompt');
      await t.input.press('ArrowUp');assert.equal(await t.value(),'First prompt');
      await t.input.press('ArrowDown');assert.equal(await t.value(),'Second prompt');
      await t.input.press('ArrowDown');assert.equal(await t.value(),'');
      await t.input.press('ArrowDown');assert.equal(await t.value(),'');
      await t.input.press('ArrowUp');await t.input.press('Escape');assert.equal(await t.value(),'');
      assert.equal(t.posted.filter(m=>m.type==='send').length,0);
      await t.input.press('ArrowUp');await t.input.press('Enter');await t.frame();
      assert.ok(t.posted.some(m=>m.type==='send' && m.text==='Second prompt'));
      assert.deepEqual(t.errors,[]);
    } finally {await t.browser.close();}
  });
  test(`${engine}: edits, selection, modifiers and composition keep their keys`,opt,async()=>{
    const t=await setup(engine);
    try {
      await t.input.fill('My unsent draft');await t.caret(0);await t.input.press('ArrowUp');assert.equal(await t.value(),'My unsent draft');
      await t.input.fill('');
      for(const key of ['Shift+ArrowUp','Alt+ArrowUp','Control+ArrowUp','Meta+ArrowUp']) {await t.input.press(key);assert.equal(await t.value(),'');}
      await t.input.evaluate(el=>el.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true})));
      await t.input.press('ArrowUp');assert.equal(await t.value(),'');
      await t.input.evaluate(el=>el.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true})));
      await t.page.waitForTimeout(60);
      await t.input.evaluate(el=>el.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowUp',isComposing:true,bubbles:true,cancelable:true})));
      assert.equal(await t.value(),'');
      await t.input.press('ArrowUp');
      await t.input.evaluate(el=>el.setSelectionRange(0,6));await t.input.press('ArrowUp');assert.equal(await t.value(),'Second prompt');
      await t.input.fill('Edited recalled prompt');await t.input.press('ArrowDown');assert.equal(await t.value(),'Edited recalled prompt');
      assert.deepEqual(t.errors,[]);
    } finally {await t.browser.close();}
  });
  test(`${engine}: multiline and wrapped prompts keep cursor movement until the edge`,opt,async()=>{
    const t=await setup(engine,[user('u1','Older'),user('u2','first line\nsecond line\nthird line')]);
    try {
      await t.input.press('ArrowUp');
      await t.caret(16);await t.input.press('ArrowUp');assert.equal(await t.value(),'first line\nsecond line\nthird line');
      await t.caret(0);await t.input.press('ArrowUp');assert.equal(await t.value(),'Older');
      await t.input.press('ArrowDown');assert.match(await t.value(),/first line/);
      await t.caret(5);await t.input.press('ArrowDown');assert.match(await t.value(),/first line/);
      await t.caret((await t.value()).length);await t.input.press('ArrowDown');assert.equal(await t.value(),'');
      const wrapped='words '.repeat(100);
      await t.show([user('u1','Older'),user('u2',wrapped)]);
      await t.input.press('ArrowUp');await t.caret(200);await t.input.press('ArrowUp');assert.equal(await t.value(),wrapped);
      await t.caret(0);await t.input.press('ArrowUp');assert.equal(await t.value(),'Older');
      assert.deepEqual(t.errors,[]);
    } finally {await t.browser.close();}
  });
  test(`${engine}: complete current-conversation prompts only, stable while messages arrive`,opt,async()=>{
    const items=[user('u1','First'),user('u2','/review'),user('u3','assistant',{kind:'assistant_message',phase:'answer'}),
      user('u4','partial',{blocks:[{type:'text',body:{preview:'partial',content:{id:'body',version:'1',size:100}}}]}),
      user('u5','with image',{blocks:[{type:'text',body:{text:'with image'}},{type:'image'}]}),
      user('u6','cut',{blocks:[{type:'text',body:{text:'cut',truncated:{reason:'limit'}}}]}),
      user('u7','',{blocks:[{type:'text',body:{text:'part one'}},{type:'paste',body:{text:'part two'}}]})];
    const t=await setup(engine,items);
    try {
      await t.input.press('ArrowUp');assert.equal(await t.value(),'part one\n\npart two');
      await t.caret(0);await t.input.press('ArrowUp');assert.equal(await t.value(),'/review');
      await t.page.evaluate(it=>yahuiChat.apply({header:{},upserts:[it]}),user('u8','Arrived later'));
      await t.input.press('ArrowUp');assert.equal(await t.value(),'First');
      await t.show([user('u1','Other conversation')],'m/conversation-b');
      await t.input.press('ArrowUp');assert.equal(await t.value(),'Other conversation');
      await t.input.press('ArrowDown');assert.equal(await t.value(),'');
      await t.show([],'m/empty');await t.input.press('ArrowUp');assert.equal(await t.value(),'');
      assert.deepEqual(t.errors,[]);
    } finally {await t.browser.close();}
  });
  test(`${engine}: slash menu and readonly composer take precedence`,opt,async()=>{
    const t=await setup(engine);
    try {
      await t.page.evaluate(()=>yahuiChat.commands({commands:[{text:'/first',origin:'builtin'},{text:'/second',origin:'builtin'}],settings:[]}));
      await t.input.fill('/');await t.input.press('ArrowDown');assert.equal(await t.value(),'/');
      assert.equal(await t.page.locator('#cmdmenu [role=option].on').getAttribute('data-cmd'),'1');
      await t.input.press('ArrowUp');assert.equal(await t.value(),'/');
      assert.equal(await t.page.locator('#cmdmenu [role=option].on').getAttribute('data-cmd'),'0');
      await t.input.fill('');
      await t.input.evaluate(el=>{el.readOnly=true;});
      await t.input.press('ArrowUp');assert.equal(await t.value(),'');
      await t.input.evaluate(el=>{el.readOnly=false;});
      await t.input.press('ArrowUp');assert.equal(await t.value(),'Second prompt');
      assert.deepEqual(t.errors,[]);
    } finally {await t.browser.close();}
  });
  test(`${engine}: Escape cancels queued attachment send before leaving history`,opt,async()=>{
    const t=await setup(engine);
    try {
      await t.input.press('ArrowUp');
      await t.page.evaluate(()=>yahuiChat.setAttachments({policy:{maxBytes:20000000,maxCount:10},chips:[{id:'a1',name:'example.png',size:1000,sent:100,state:'uploading'}]}));
      await t.input.press('Enter');
      assert.equal(JSON.parse(await t.page.evaluate(()=>yahuiChat.attachments())).queued,true);
      await t.input.press('Escape');
      assert.equal(JSON.parse(await t.page.evaluate(()=>yahuiChat.attachments())).queued,false);
      assert.equal(await t.value(),'Second prompt');
      assert.equal(t.posted.filter(m=>m.type==='send').length,0);
      await t.input.press('Escape');assert.equal(await t.value(),'');
      assert.deepEqual(t.errors,[]);
    } finally {await t.browser.close();}
  });

}
