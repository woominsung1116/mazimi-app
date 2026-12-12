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
