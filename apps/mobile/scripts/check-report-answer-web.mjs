// Replay only. The browser never reaches an external API or a real account.
import assert from 'node:assert/strict';
import {serveExport,launchBrowser} from './web-check-kit.mjs';
const {origin,close}=await serveExport(process.argv[2]);
let browser;
try {
  browser=await launchBrowser();
  const guest=await browser.newPage({viewport:{width:375,height:740}});
  await guest.route('**/*',r=>new URL(r.request().url()).origin===origin?r.continue():r.abort());
  await guest.goto(origin+'/help');
  await guest.getByText('비서 답변이 잘못됐어요').waitFor({timeout:10000});
  await guest.getByText('개인정보처리방침 및 연락처 보기').click();
  await guest.waitForURL('**/privacy-policy',{timeout:6000});
  await guest.goto(origin+'/account');
  await guest.getByText('로그인 후 계정을 삭제할 수 있어요').waitFor({timeout:8000});
  assert.equal(await guest.getByLabel('탈퇴 확인').count(),0);
  await guest.close();
  const context=await browser.newContext({viewport:{width:390,height:844}});
  await context.addInitScript(()=>{
    sessionStorage.setItem('mazimi_auth_token','fixture-only-token');
    localStorage.setItem('mazimi_consent_v1',JSON.stringify({required:{termsAgreed:true,privacyAgreed:true,agreedAt:'2026-12-07',termsVersion:'2026-12-08',privacyVersion:'2026-12-08'},healthInsurance:{agreed:false}}));
  });
  const posts=[], errors=[];
  const item={id:'fixture',title:'평가용 대화',updated_at:'2026-12-13T00:00:00Z'};
  const id='aaaaaaaa-1111-4111-8111-111111111111';
  await context.route('**/*',async route=>{
    const req=route.request(),url=new URL(req.url()),path=url.pathname;
    if(!path.startsWith('/api/v1/'))return url.origin===origin?route.continue():route.abort();
    let body={items:[]};
    if(path.endsWith('/auth/me'))body={id:'fixture-user',role:'user'};
    else if(path.endsWith('/my/terms-consent'))body={required:false,terms_version:'2026-12-08',privacy_version:'2026-12-08',agreed_at:'2026-12-11T00:00:00Z'};
    else if(path.endsWith('/profile'))body={profile:{birth_year:2001,region_code:'busan'}};
    else if(path.endsWith('/conversations'))body={items:[item],retention_days:365};
    else if(path.endsWith('/conversations/fixture'))body={...item,messages:[{id:'user',role:'user',content:'테스트 질문',run_id:id},{id:'reply',role:'assistant',content:'테스트 답변',run_id:id}],runs:[]};
    else if(path.endsWith('/report')){
      posts.push([req.method(),path,req.postData()]);
      body={reported:true};
    }
    return route.fulfill({status:200,contentType:'application/json',body:JSON.stringify(body)});
  });
  const page=await context.newPage();page.setDefaultTimeout(6500);
  page.on('pageerror',e=>errors.push(e.message));
  await page.goto(origin+'/agent-history');
  await page.getByText(item.title).click();
  const action=label=>page.getByRole('button',{name:label,exact:true}).click();
  await action('이 답변 신고');await action('취소');
  assert.equal(posts.length,0);
  await action('이 답변 신고');await action('신고하기');
  await page.getByText('신고가 접수됐어요.').waitFor();
  assert.deepEqual(posts,[['POST','/api/v1/assistant/runs/'+id+'/report',null]]);
  assert.deepEqual(errors,[]);
  console.log(JSON.stringify({passed:true,checks:['confirmation','cancel','one owner report','no transcript']}));
}finally{await browser?.close();await close();}
