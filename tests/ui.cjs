/* Run with NODE_PATH pointing to an installed Playwright package.
   Browser fixtures exercise the UI without touching host cleanup resources. */
const { chromium } = require('playwright');
const fs=require('node:fs');
const http=require('node:http');
const path=require('node:path');
const assert=require('node:assert/strict');
const root=path.join(__dirname,'..');
const output=process.env.UI_ARTIFACTS||'/tmp/disk-monitor-ui';
const gb=1024**3;
const actions=[
  {action:'safe',title:'Nettoyage prudent complet',risk:'safe',description:'Caches anciens, images sans tag et journaux archivés. Les volumes et conteneurs sont conservés.'},
  {action:'docker_builder',title:'Caches de tous les builders Docker',risk:'safe',description:'Cache inutilisé depuis 24 h. Les prochaines constructions pourront être plus lentes.'},
  {action:'docker_images',title:'Images Docker anciennes',risk:'safe',description:'Images sans tag de plus de 7 jours.'},
  {action:'docker_system_prune',title:'Docker system prune',risk:'danger',description:'Supprime les conteneurs arrêtés, réseaux inutilisés, images dangling et caches de build. Ne supprime pas les volumes. Les conteneurs arrêtés perdent leur couche inscriptible.'},
  {action:'npm',title:'Cache npm ancien',risk:'safe',description:'Fichiers non consultés depuis 7 jours.'},
  {action:'pip',title:'Cache pip ancien',risk:'safe',description:'Fichiers non consultés depuis 7 jours.'},
  {action:'logs',title:'Journaux archivés',risk:'caution',description:'Conserve les 200 Mo les plus récents.'},
  {action:'docker_containers',title:'Conteneurs arrêtés sélectionnés',risk:'danger',description:'La couche inscriptible sera perdue. Les volumes sont conservés.'},
  {action:'docker_volumes',title:'Volumes détachés sélectionnés',risk:'danger',description:'Suppression définitive des données. Une sélection explicite est nécessaire.'}
];
const history=[{action:'safe',status:'ok',space_freed_bytes:509247488,created_at:'2026-11-27T12:00:00Z',details:JSON.stringify({steps:[{step:'npm',ok:true,output:'Cache supprimé'},{step:'logs',ok:true}],measurement:'Différence réelle de l’espace disponible.'})},{action:'docker_builder',status:'partial',space_freed_bytes:2*gb,created_at:'2026-11-26T08:30:00Z',details:JSON.stringify({steps:[{step:'builder:default',ok:false,error:'Builder temporairement indisponible.'}]})},{action:'npm',status:'ok',space_freed_bytes:gb/2,created_at:'2026-11-25T11:00:00Z',details:'Ancien compte rendu texte'}];
const stats={use_percent:73.9,free:40*gb,used:111*gb,total:157*gb,reserved:6*gb,inodes_free:8793210,docker:{summary:[{Type:'Images',Size:'7.9GB',TotalCount:29,Active:24},{Type:'Containers',Size:'12MB',TotalCount:27,Active:27},{Type:'Local Volumes',Size:'10.3GB',TotalCount:67,Active:19},{Type:'Build Cache',Size:'18GB',TotalCount:130,Active:97}]}};
const analysis={note:'Les volumes détachés peuvent contenir des données importantes. Les mesures partielles sont signalées.',docker:{containers:[{ID:'a'.repeat(64),Names:'ancien-preview',Status:'Exited (0) 2 days ago'},{ID:'b'.repeat(64),Names:'production-db',Status:'Up 7 days'}],unattached_volumes:[{Name:'projet-ancien_database_data_avec_un_nom_tres_long_pour_verifier_le_mobile',Driver:'local'}],dangling_images:[]},directories:[{path:'/opt',bytes:24*gb,partial:true},{path:'/root/.local/share',bytes:18*gb},{path:'/var/lib/containerd',bytes:25*gb,partial:true},{path:'/var/lib',error:'Certaines zones ne sont pas lisibles avec les permissions du conteneur.'}],builders:[{builder:'default',records:[{}],reclaimable_unshared_bytes:2*gb},{builder:'ade-build',records:[],reclaimable_unshared_bytes:0}]};
const server=http.createServer((req,res)=>{
  const files={'/':'static/index.html','/assets/app.css':'static/app.css','/assets/app.js':'static/app.js'};
  const route=files[req.url?.split('?')[0]];
  if(!route){res.writeHead(404);res.end();return;}
  res.setHeader('Content-Type',route.endsWith('.css')?'text/css':route.endsWith('.js')?'text/javascript':'text/html');res.end(fs.readFileSync(path.join(root,route)));
});
async function overflow(page,label){
  const result=await page.evaluate(()=>({width:document.documentElement.clientWidth,scroll:document.documentElement.scrollWidth}));
  assert.ok(result.scroll<=result.width,label+': horizontal overflow '+JSON.stringify(result));
}
(async()=>{
  fs.mkdirSync(output,{recursive:true});await new Promise(r=>server.listen(18081,'127.0.0.1',r));
  const browser=await chromium.launch({headless:true,args:['--no-sandbox']});
  try {
    for(const width of [320,390,768,1440]){
      const context=await browser.newContext({viewport:{width,height:width===1440?1000:844},isMobile:width<700,deviceScaleFactor:1});
      const page=await context.newPage(),errors=[];let failLogin=true,expire=false,executeCalls=0,analysisCalls=0;
      page.on('pageerror',e=>errors.push(e.message));
      await page.route('**/*',async route=>{
        const req=route.request(),url=new URL(req.url());
        if(url.pathname==='/'||url.pathname.startsWith('/assets/'))return route.continue();
        let body={};try{body=req.postDataJSON()||{};}catch{}
        const respond=(data,status=200)=>route.fulfill({status,contentType:'application/json',body:JSON.stringify(data)});
        if(url.pathname==='/auth/login'){if(failLogin){failLogin=false;return respond({detail:'Identifiants incorrects'},401);}return respond({token:'ui-test-only'});}
        if(url.pathname==='/auth/me')return respond({email:'admin@example.com',role:'admin'});
        if(url.pathname==='/disks/stats')return respond(stats);
        if(url.pathname==='/disks/actions')return respond(actions);
        if(url.pathname==='/disks/history')return respond(history);
        if(url.pathname==='/admin/policy')return respond({enabled:false,threshold:80,interval_minutes:360});
        if(url.pathname==='/admin/cronicle/config')return respond({url:'https://cronicle.exemple.com',api_key_set:true});
        if(url.pathname==='/disks/analysis'){analysisCalls++;return respond(analysis);}
        if(url.pathname==='/disks/cleanup/preview')return respond({id:'preview',action:body.action,targets:body.targets,expires:Math.floor(Date.now()/1000)+(expire?-1:600),confirmation:body.targets.length?'SUPPRIMER '+body.targets.join(','):'NETTOYER',details:body.targets.length?{resources:body.targets}:{builders:['default','ade-build'],estimate:{files:24,bytes:2*gb}}});
        if(url.pathname==='/disks/cleanup/execute'){executeCalls++;return respond({ok:true,freed:gb/2});}
        return respond({detail:'Unexpected route '+url.pathname},500);
      });
      await page.goto('http://127.0.0.1:18081');
      await overflow(page,'login '+width);
      await page.screenshot({path:path.join(output,'login-'+width+'.png'),fullPage:true});
      await page.locator('#email').fill('test@example.com');await page.locator('#password').fill('test-password');
      await page.locator('#togglePassword').click();assert.equal(await page.locator('#password').getAttribute('type'),'text');
      await page.locator('#loginForm button[type=submit]').click();await page.locator('#loginError:not(.hidden)').waitFor();
      assert.equal(await page.locator('#loginError').textContent(),'Identifiants incorrects');
      await page.locator('#loginForm button[type=submit]').click();await page.locator('#dashboardData:not(.hidden)').waitFor();
      assert.equal(await page.locator('#metrics .metric').count(),4);assert.equal(await page.locator('#recentHistory .activity-row').count(),3);
      await overflow(page,'overview '+width);await page.screenshot({path:path.join(output,'overview-'+width+'.png'),fullPage:true});
      const nav=width>=1000?'.desktop-nav':'.mobile-nav';
      await page.locator(nav+' [data-view=cleanup]').click();await overflow(page,'cleanup '+width);
      assert.equal(await page.locator('#actions .action-card').count(),9);
      await page.locator('#actions .action-card').first().getByRole('button').click();await page.locator('dialog[open]').waitFor();
      assert.equal(await page.locator('#confirm').isDisabled(),true);await page.locator('#confirmation').fill('wrong');assert.equal(await page.locator('#confirm').isDisabled(),true);
      await page.locator('#confirmation').fill('NETTOYER');assert.equal(await page.locator('#confirm').isDisabled(),false);
      await overflow(page,'preview '+width);await page.screenshot({path:path.join(output,'preview-'+width+'.png'),fullPage:true});
      await page.locator('#cancel').click();assert.equal(executeCalls,0);
      await page.locator(nav+' [data-view=analysis]').click();await page.locator('#analyze').click();await page.locator('.resource-list').first().waitFor();
      assert.equal(await page.locator('.resource-row input[aria-label^="Sélectionner "]').count(),2,'active container excluded');
      await page.locator('.resource-row input[aria-label^="Sélectionner "]').last().check();await page.locator('#inventory .panel').nth(1).getByRole('button').click();
      await page.locator('dialog[open]').waitFor();
      assert.equal(await page.locator('dialog').getAttribute('class'),'dialog-danger');
      await page.locator('#confirmation').fill('NETTOYER');assert.equal(await page.locator('#confirm').isDisabled(),true);
      await overflow(page,'danger preview '+width);await page.locator('#cancel').click();
      await overflow(page,'analysis '+width);await page.screenshot({path:path.join(output,'analysis-'+width+'.png'),fullPage:true});
      await page.locator(nav+' [data-view=cleanup]').click();expire=true;
      await page.locator('#actions .action-card').first().getByRole('button').click();await page.locator('dialog[open]').waitFor();await page.locator('#confirmation').fill('NETTOYER');assert.equal(await page.locator('#confirm').isDisabled(),true);await page.locator('#cancel').click();expire=false;
      await page.locator('#actions .action-card').first().getByRole('button').click();await page.locator('#confirmation').fill('NETTOYER');await page.locator('#confirm').click();await page.locator('#view-activity:not(.hidden)').waitFor();assert.equal(executeCalls,1);await overflow(page,'activity '+width);
      const analysisRefresh=page.waitForResponse(r=>r.url().endsWith('/disks/analysis'));await page.locator(nav+' [data-view=analysis]').click();await analysisRefresh;assert.equal(analysisCalls,2,'analysis refreshes after cleanup');
      await page.locator('.topbar [data-view=settings]').click();await overflow(page,'settings '+width);await page.screenshot({path:path.join(output,'settings-'+width+'.png'),fullPage:true});
      await page.locator(width>=1000?'#logout':'#mobileLogout').click();await page.locator('#auth:not(.hidden)').waitFor();assert.equal(await page.evaluate(()=>sessionStorage.getItem('disk-token')),null);
      assert.deepEqual(errors,[]);console.log('PASS '+width+'px: login, navigation, overflow, analysis selection, confirmations, expiry, execution, settings, logout');
      await context.close();
    }
  }finally{await browser.close();server.close();}
})().catch(error=>{console.error(error);server.close();process.exitCode=1;});
