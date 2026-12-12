const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');
require.extensions['.ts'] = (module, filename) => module._compile(ts.transpileModule(fs.readFileSync(filename, 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true } }).outputText, filename);
const {guidedApplication, readStage, pageOrigin, locateApplication, loginAfterRefresh, browserStep} = require('../lib/applicationWeb.ts');
const origin = 'https://agency.example.go.kr';
const dest = {url:origin+'/apply', origin, evidence:'link_resolver', kind:'application'};
const policy = {can_prepare:true, workflow:{no_application_required:false}, destination:dest};
const plan = {policy, selected_channel:'online',page_guidance:true};

test('only current agency applications on the selected channel permit device guidance', () => {
  assert.equal(guidedApplication(plan),dest.url);
  for(const patch of [{page_guidance:false},{selected_channel:'visit'},{selected_channel:null},
      {policy:{...policy,can_prepare:false}},{policy:{...policy,workflow:{no_application_required:true}}}])
    assert.equal(guidedApplication({...plan,...patch}),null);
  for (const patch of [{evidence:'official_url'},{kind:'information'},{kind:'portal'},
      {origin:'https://other.go.kr'},{url:'https://gov.kr.evil.org/login',origin:'https://gov.kr.evil.org'}])
    assert.equal(guidedApplication({...plan,policy:{...policy,destination:{...dest,...patch}}}),null);
  for(const url of ['http://foo.go.kr','javascript:void(0)','https://agency.example.go.kr@evil.org/','https://foo.go.kr:8443/'])
    assert.equal(pageOrigin(url),null);
  for(const data of ['approved','submitted','payment?amount=1','outside','{"tool":"bookmark"}','https://evil.org'])
    assert.equal(readStage(data),null);
});

test('same WebView login requires the refreshed exact agency step and an online choice', () => {
  for(const [site,url,login] of [
    ['gg24','https://gg24.gg.go.kr/svcreqst/selectSvcReqst.do?svc_seq=850','https://gg24.gg.go.kr/login/login.do'],
    ['naju_photo','https://www.naju.go.kr/najuyouth/policy/index?mode=apply&idx=4','https://www.naju.go.kr/www/support/member_login?return_url=/'],
    ['naju_suit','https://www.naju.go.kr/najuyouth/policy/index?mode=apply&idx=3','https://www.naju.go.kr/www/support/member_login?return_url=/'],
    ['ggcare','https://www.gg.go.kr/ggcare/hmpg/srap/appl/srapInfoForm.do','https://www.gg.go.kr/ggcare/hmpg/user/logi/login.do']
  ]) {
    const origin = new URL(url).origin;
    const step = {site,origin,fingerprint:'a'.repeat(64),can_submit:false};
    const policy = {can_prepare:true,can_submit:false,workflow:{channels:[{id:'online'}]},
      destination:{...dest,url,origin}};
    const current = {...plan,policy,browser_step:step,selected_channel:null};
    assert.deepEqual(loginAfterRefresh(step,current),{url,login});
    for(const patch of [{progress_reset:true},{selected_channel:'visit'},{page_guidance:false},
      {browser_step:undefined},{browser_step:{...step,fingerprint:'b'.repeat(64)}},
      {policy:{...policy,workflow:{channels:[]}}},{policy:{...policy,can_submit:true}},
      {policy:{...policy,destination:{...policy.destination,url:url+'&next=x'}}}])
      assert.equal(loginAfterRefresh(step,{...current,...patch}),null);
    for(const patch of [{site:'constructor'},{can_submit:true},{origin:'https://wrong.go.kr'},{fingerprint:'bad'}])
      assert.equal(browserStep({...step,...patch}),null);
  }
});

// Set MAZIMI_TEST_CHROME to a Chromium executable and supply Playwright to run
// the local browser fixture. Every network request is fulfilled in-process.
test('human handover in the same document, without reading inputs or triggering actions',
 {skip:!process.env.MAZIMI_TEST_CHROME},async () => {
  const browser=await require('playwright').chromium.launch({executablePath:process.env.MAZIMI_TEST_CHROME,headless:true});
  try {
    const page=await browser.newPage();
    await page.route('**/*', route => route.fulfill({contentType:'text/html; charset=utf-8',body:
      '<main><div style="height:1400px"></div><button hidden>결제</button><section></section></main>'}));
    await page.goto(dest.url);
    await page.evaluate(() => {
      window.received=[];window.clicks=0;window.reads=0;
      window.ReactNativeWebView={postMessage:data=>window.received.push(data)};
      document.addEventListener('click',()=>window.clicks++);
      const get=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').get;
      Object.defineProperty(HTMLInputElement.prototype,'value',{get(){window.reads++;return get.call(this)}});
    });
    for(const [step,content] of Object.entries({
      identity:'<input autocomplete="one-time-code" value="mock"><button>인증하기</button>',
      form:'<input type="text" value="mock"><button>다음</button>',
      payment:'<input autocomplete="cc-number" value="mock"><button>결제 승인</button>',
      submit:'<button>최종 제출</button>',manual:'<button>신청하기</button>'
    })){
      await page.evaluate(html=>{document.querySelector('section').innerHTML=html;window.received=[];window.clicks=0;window.scrollTo(0,0);},content);
      await page.evaluate(locateApplication('https://other.go.kr'));
      assert.deepEqual(await page.evaluate(()=>window.received),[]);
      await page.evaluate(locateApplication(origin));
      assert.deepEqual(await page.evaluate(()=>[window.received,window.reads,window.clicks,window.scrollY>0]),[[step],0,0,true]);
      await page.locator('section button').click();
      assert.equal(await page.evaluate(()=>window.clicks),1);
      assert.equal(page.url(),dest.url);
    }
  } finally {await browser.close();}
});

const {webSession}=require('../lib/formFill/webSession.ts');
const intake={origin:'https://test.invalid',program:'housing-test',round:'fixture-a',session:'fixture-session'};
const draft={rank:'1',district:'모의지역',residence:'테스트 거주지'};
const identity={name:'테스트',birthDate:'2000-01-01',phone:'000-0000-0000'};
function mockAgency() {
  const review={...intake,...draft,version:'v1',expires:Date.now()+60000};
  let submits=0, auth=false, requests=0, received=false;
  return {
    fields:Object.keys(draft),canAutofill:true,canSubmit:true,current:async()=>intake,
    requestIdentity:async()=>{requests++},authenticated:async()=>auth,
    approvePhone:()=>{auth=true},prepare:async()=>{},readReview:async()=>({...review}),
    submit:async()=>{submits++;received=true},
    receipt:async attempt=>received?{...intake,attempt,version:'v1',reference:'TEST-123'}:null,
    counts:()=>({submits,requests}),review,
  };
}
async function staged(p) {
  const flow=webSession(p,intake,'attempt-1');
  await flow.requestIdentity(identity,false);
  assert.deepEqual(p.counts(),{submits:0,requests:0});
  await flow.requestIdentity(identity,true);
  assert.equal(await flow.resume(),false);
  await assert.rejects(()=>flow.draft(draft));
  p.approvePhone();
  assert.equal(await flow.resume(),true);
  const reviewed=await flow.draft(draft);
  assert.deepEqual(p.counts(),{submits:0,requests:1});
  return {flow,reviewed};
}
test('identity and submission are distinct, single-use actions bound to the reviewed application',async()=>{
  for(const patch of [{rank:'2'},{district:'다른 지역'},{round:'b'},{version:'v2'},{session:'other'},{expires:0}]){
    const p=mockAgency(), {flow,reviewed}=await staged(p);
    await assert.rejects(()=>flow.confirm({...reviewed},true));
    await assert.rejects(()=>flow.confirm(reviewed,false));
    Object.assign(p.review,patch);
    await assert.rejects(()=>flow.confirm(reviewed,true));
    assert.equal(flow.stage(),'changed');assert.equal(p.counts().submits,0);
  }
  const p=mockAgency(),{flow,reviewed}=await staged(p);
  const [result,duplicate]=await Promise.allSettled([flow.confirm(reviewed,true),flow.confirm(reviewed,true)]);
  assert.equal(result.value.reference,'TEST-123');assert.equal(duplicate.status,'rejected');
  assert.equal(p.counts().submits,1);assert.equal(flow.stage(),'received');
});
test('lost response only permits checking the same receipt, never an automatic retry',async()=>{
  const p=mockAgency(), original=p.submit;
  p.submit=async()=>{await original();throw Error('lost response')};
  const {flow,reviewed}=await staged(p);
  assert.equal(await flow.confirm(reviewed,true),null);
  const read=p.receipt;p.receipt=async()=>({...await read(),round:'wrong'});
  assert.equal(await flow.receipt(),null);assert.equal(flow.stage(),'unknown');
  await assert.rejects(()=>flow.confirm(reviewed,true));
  p.receipt=read;assert.equal((await flow.receipt()).reference,'TEST-123');assert.equal(p.counts().submits,1);
});
test('no ordinary web channel can request identity and a cancelled session cannot resume',async()=>{
  const p=mockAgency();p.canSubmit=false;
  await assert.rejects(()=>webSession(p,intake,'a').requestIdentity(identity,true));
  assert.equal(p.counts().requests,0);
  p.canSubmit=true;
  const {flow,reviewed}=await staged(p);flow.cancel();
  await assert.rejects(()=>flow.confirm(reviewed,true));assert.equal(p.counts().submits,0);
});
test('isolated agency page progresses through user identity, review and a matching receipt',
 {skip:!process.env.MAZIMI_TEST_CHROME},async()=>{
  const b=await require('playwright').chromium.launch({executablePath:process.env.MAZIMI_TEST_CHROME,headless:true});
  try {
    const page=await b.newPage({viewport:{width:400,height:640},locale:'ko-KR',serviceWorkers:'block'});
    const target=intake.origin+'/training';
    // No real site, credentials, cookies, request destination or submission.
    await page.route('**/*',r=>r.request().url()===target?r.fulfill({contentType:'text/html; charset=utf-8',body:`
      <style>body{font:16px sans-serif;padding:22px;line-height:1.6;color:#143934}input,button{box-sizing:border-box;display:block;width:100%;padding:12px;margin:4px 0 12px;border:1px solid #91c1ba;border-radius:9px}button{color:white;background:#126e60}small{color:#865215}</style>
      <small>검증용 가상 기관 · 실제 접수 불가</small><h2>청년 주거 지원 모의 신청</h2>
      <section id="auth"><button id="ask">모의 인증 요청</button><button id="phone" disabled>사용자가 휴대폰에서 승인</button></section>
      <section id="fields" hidden><label>신청 지역<input id="district"></label><label>신청 순위<input id="rank"></label><label>거주 정보<input id="residence"></label>
      <button id="finish">입력 내용 확인 후 제출 승인</button></section><p id="receipt"></p>
      <script>ask.onclick=()=>phone.disabled=false;phone.onclick=()=>{auth.hidden=true;fields.hidden=false};
      finish.onclick=()=>{fields.hidden=true;receipt.innerText="모의 접수증 TEST-123"};</script>`}):r.abort());
    await page.goto(target);
    const p=mockAgency(),snap=async name=>{
      if(process.env.MAZIMI_MOCK_OUTPUT) await page.screenshot({path:path.join(process.env.MAZIMI_MOCK_OUTPUT,name+'.png')});
    };
    p.requestIdentity=async()=>page.click('#ask');
    p.authenticated=async()=>page.isVisible('#fields');
    p.prepare=async values=>{for (const key of ['district','rank','residence']) await page.fill('#'+key,values[key])};
    p.readReview=async()=>({...p.review,...await page.evaluate(()=>({district:district.value,rank:rank.value,residence:residence.value}))});
    p.submit=async expected=>{
      assert.deepEqual(await p.readReview(),expected);assert.equal(page.url(),target);
      await page.click('#finish');
    };
    p.receipt=async attempt=>{const ref=(await page.textContent('#receipt')).match(/TEST-\d+/);return ref?{...intake,attempt,version:'v1',reference:ref[0]}:null};
    const flow=webSession(p,intake,'browser-test');
    await flow.requestIdentity(identity,true);await snap('모의신청-인증');
    assert.equal(await flow.resume(),false);
    await page.click('#phone');assert.equal(await flow.resume(),true);
    const review=await flow.draft(draft);await snap('모의신청-검토');
    assert.equal(await page.textContent('#receipt'),'');
    assert.equal((await flow.confirm(review,true)).reference,'TEST-123');await snap('모의신청-접수증');
    assert.equal(page.url(),target);
  } finally {await b.close()}
});

const G=require('../lib/applicationGuide.ts');
const records=[
 ['gov24','AB123','https://plus.gov.kr/portal/benefitV2/benefitTotalSrvcList/benefitSrvcDtl?svcSeq=21&bnefType=all&svcId=AB123'],
 ['gov24','AB123','https://www.gov.kr/portal/rcvfvrSvc/dtlEx/AB123'],
 ['bokjiro_local','WLF00000001','https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00000001&wlfareInfoReldBztpCd=02'],
 ['bokjiro_national','WLF00000001','https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00000001&wlfareInfoReldBztpCd=01'],
 ['youth','123','https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/123'],
];
function cataloguePlan([site,id,url]=records[0]) {
  return {title:'생활 지원',revision:'r1',selected_channel:'visit',progress_reset:false,form_route:'guided',
    tasks:[{kind:'document',title:'재학증명서'},{kind:'eligibility',title:'조건 확인'}],
    assistance:{mode:'choose',channels:['visit','online'],period:'상시',office:'주민센터',inquiry:'문의처',instructions:['신청 안내'],record:{site,id,fingerprint:'f'.repeat(64)}},
    policy:{can_prepare:true,can_submit:false,can_autofill:false,notice_destination:{url,origin:new URL(url).origin,kind:'information',evidence:'link_resolver'}}};
}
test('public information records require exact site, path, ID, evidence and a new matching plan',()=>{
  for(const r of records){
    const p=cataloguePlan(r);
    assert.equal(G.refreshedRecord(p,p),r[2]);
    assert.equal(guidedApplication(p),null);
    for(const bad of [r[2]+'2',r[2]+'#test',r[2]+'&next=auth',r[2]+'&svcId='+r[1],r[2].replace('https://','https://foo@'),r[2].replace('.kr/','.kr.elsewhere.org/')])
      assert.equal(G.recordAddress(cataloguePlan([r[0],r[1],bad])),null,bad);
    for(const patch of [{revision:'r2'},{selected_channel:'phone'},{progress_reset:true},{assistance:{...p.assistance,record:null}},
      {policy:{...p.policy,can_autofill:true}},{policy:{...p.policy,can_submit:true}},
      {assistance:{...p.assistance,mode:'restricted'}},{assistance:{...p.assistance,record:{...p.assistance.record,fingerprint:'c'.repeat(64)}}}])
      assert.equal(G.refreshedRecord(p,{...p,...patch}),null);
  }
});
test('a public preparation note follows the selected channel and never copies profile or task detail',()=>{
  const p=cataloguePlan();
  p.profile={phone:'not-public'};p.tasks[0].detail='not-public';
  assert.equal(G.activeMode(p),'visit');
  const n=G.guideNote(p);
  assert.match(n.checklist,/주민센터/);assert.match(n.checklist,/재학증명서/);
  assert.doesNotMatch(n.checklist+n.message,/not-public/);
  assert.match(n.message,/방문/);
  p.selected_channel='online';assert.match(G.guideNote(p).message,/첨부파일/);
  p.selected_channel='postal';assert.equal(G.activeMode(p),'choose');
  for(const mode of ['automatic','redeem','unavailable','restricted']){
    p.assistance.mode=mode;
    assert.doesNotMatch(G.guideNote(p).checklist,/재학증명서/);
  }
  for(const s of ['대신 신청해줘','신청 준비 좀 해줘','이거 신청해줘','이 혜택 신청 도와주세요'])assert.equal(G.asksToPrepare(s),true,s);
  for(const s of ['신청하지마','신청 방법은?','이름 홍길동 신청해줘','신청 완료했어','대신 결제해줘','신청하고 서명해줘']) assert.equal(G.asksToPrepare(s),false,s);
});

const {insertFocused,findSection}=require('../lib/formFill/agency.ts');
const {receiptName,receiptScreen}=require('../lib/formFill/receipt.ts');
const entry='https://gg24.gg.go.kr/svcreqst/selectSvcReqst.do?svc_seq=850';
const application={...cataloguePlan(),form_route:'web',selected_channel:'online',page_guidance:true,
  policy:{can_prepare:true,can_submit:false,can_autofill:false,workflow:{channels:[{id:'online'}],no_application_required:false},
    destination:{url:entry,origin:new URL(entry).origin,kind:'application',evidence:'link_resolver'}}};
const selected={kind:'name',label:'성명',sensitive:false,value:'가상예제'};
test('a direct insertion binds the reviewed beneficiary, route and field, never an identity or consent',()=>{
  const give=(p,row=selected,ok=true,url=entry)=>insertFocused(application,p,url,row,ok);
  assert.ok(give(application));
  assert.equal(give(application,selected,false),null);
  for(const change of [{revision:'new'},{title:'different'},{selected_channel:'visit'},{progress_reset:true},
    {policy:{...application.policy,can_submit:true}},{form_route:'guided'}]) assert.equal(give({...application,...change}),null);
  for(const patch of [{sensitive:true},{kind:'rrn'},{kind:'birth_date'},{kind:'account'},{kind:'signature'},
    {kind:'constructor'},{value:'<script>'},{value:'otp-1234'}])assert.equal(give(application,{...selected,...patch}),null);
  assert.equal(give(application,selected,true,entry+'&next=login'),null);
  for(const row of records){
    const p=cataloguePlan(row);
    assert.ok(findSection(p,'method'));assert.ok(findSection(p,'files'));
    assert.equal(findSection({...p,progress_reset:true},'method'),null);
    assert.equal(findSection(p,'submit'),null);
  }
});
test('receipt titles are local, cleaned, single use and account bound',()=>{
  assert.equal(JSON.stringify(receiptScreen('a','p','우리 장학금')).includes('장학금'),false);
  assert.equal(receiptName('b','p'),'신청 접수증');
  receiptScreen('a','p','우리\n장학금');
  assert.equal(receiptName('a','p'),'우리 장학금 · 접수증');
  assert.equal(receiptName('a','p'),'신청 접수증');
  receiptScreen('a','p','우리 장학금');
  assert.equal(receiptName('a','different'),'신청 접수증');
});
test('only the focused empty applicant field is changed, no auth, submit, extra fields or request',
 {skip:!process.env.MAZIMI_TEST_CHROME},async()=>{
 const browser=await require('playwright').chromium.launch({executablePath:process.env.MAZIMI_TEST_CHROME,headless:true});
 try{
   const page=await browser.newPage();let outgoing=0;
   await page.route('**/*',route=>{
     if(route.request().url()!==entry){outgoing++;return route.abort()}
     return route.fulfill({contentType:'text/html; charset=utf-8',body:
       '<form method="post" action="/save"><label for="a">신청인 성명</label><input id="a"><input id="b"><button>최종 제출</button></form>'});
   });
   await page.goto(entry);
   const script=insertFocused(application,application,entry,selected,true);
   const html=await page.evaluate(()=>document.body.innerHTML);
   await page.evaluate(()=>{window.clicks=0;window.submits=0;document.addEventListener('click',()=>clicks++);document.addEventListener('submit',e=>{e.preventDefault();submits++});});
   for(const [content,expected] of [
     [html,'가상예제'],[html.replace('신청인','보호자'),''],[html.replace('신청인 성명','인증번호'),''],
     [html+'<input type="password">',''],[html+'<input autocomplete="cc-number">',''],
     [html.replace('id="a"','id="a" value="기존"'),'기존'],[html.replace('/save','https://other.invalid/save'),''],
     [html.replace('id="a"','id="a" readonly'),''],[html.replace('id="a"','id="a" name="otp"'),''],
     [html.replace('method="post"','method="get"'),'']]){
     await page.evaluate(body=>{document.body.innerHTML=body;document.querySelector('#a').focus()},content);
     await page.evaluate(script);
     assert.deepEqual(await page.evaluate(()=>[a.value,b.value,clicks,submits]),[expected,'',0,0]);
   }
   await page.evaluate(body=>{document.body.innerHTML=body;history.replaceState(null,'','/login');document.querySelector('#a').focus()},html);
   await page.evaluate(script);assert.equal(await page.inputValue('#a'),'');assert.equal(outgoing,0);
 }finally{await browser.close()}
});

test('different agency schemas bind every reviewed value and refuse extra fields, changed information and unrelated receipts',async()=>{
  for(const fields of [{school:'테스트대',semester:'2',grade:'3'},{exam:'모의 어학 시험',examDate:'2026-12-11'},{event:'청년 문화행사',venue:'테스트관'}]){
    const p=mockAgency();p.fields=Object.keys(fields);
    const record={...intake,program:Object.keys(fields)[0]};
    p.current=async()=>record;
    const snapshot={...record,...fields,version:'rev',expires:Date.now()+30000};
    p.readReview=async()=>({...snapshot});
    p.receipt=async()=>({...record,attempt:'other',reference:'test',version:'rev'});
    const start=async()=>{
      const flow=webSession(p,record,'attempt');
      await flow.requestIdentity(identity,true);p.approvePhone();await flow.resume();return flow;
    };
    const bad=await start();
    await assert.rejects(bad.draft({...fields,otp:'no'}));
    const flow=await start();
    const review=await flow.draft(fields);
    snapshot[p.fields[0]]='변경됨';
    await assert.rejects(flow.confirm(review,true));assert.equal(p.counts().submits,0);
    Object.assign(snapshot,fields);
    const next=await start();const fresh=await next.draft(fields);
    assert.equal(await next.confirm(fresh,true),null);assert.equal(next.stage(),'unknown');
    p.receipt=async attempt=>({...record,attempt,reference:'test',version:'rev'});
    assert.equal((await next.receipt()).attempt,'attempt');assert.equal(p.counts().submits,1);
  }
});
