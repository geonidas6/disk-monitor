'use strict';
const $ = id => document.getElementById(id);
const views = {
  overview: ['Vue d’ensemble', 'VOTRE SERVEUR, EN UN COUP D’ŒIL', 'L’essentiel pour garder un stockage en bonne santé.'],
  cleanup: ['Nettoyage', 'DE LA PLACE POUR L’ESSENTIEL', 'Choisissez ce que vous souhaitez libérer, à votre rythme.'],
  analysis: ['Analyse du stockage', 'COMPRENDRE VOTRE ESPACE', 'Identifiez ce qui occupe votre disque avant de décider.'],
  activity: ['Activité', 'CHAQUE ACTION LAISSE UNE TRACE', 'Retrouvez les résultats et les détails de vos nettoyages.'],
  settings: ['Paramètres', 'À VOTRE RYTHME', 'Configurez la surveillance et la planification du serveur.']
};
const actionNames = { safe: 'Nettoyage prudent complet', docker_prune: 'Nettoyage prudent complet', docker_builder: 'Caches de construction Docker', docker_images: 'Images Docker anciennes', docker_system_prune: 'Docker system prune', npm: 'Cache npm', pip: 'Cache pip', logs: 'Journaux archivés', docker_containers: 'Conteneurs arrêtés', docker_volumes: 'Volumes détachés', cronicle_redeploy: 'Synchronisation Cronicle' };
const statuses = {ok:'Terminé',partial:'Partiel',error:'Échec',running:'En cours',interrupted:'Interrompu'};
let token = sessionStorage.getItem('disk-token') || '', plan = null, currentView = 'overview';
let historyRows = [], actionCatalog = [], refreshing = false, expiryTimer = null, toastTimer = null, executionBusy = false;
let analysisStale = false;

function el(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = String(text);
  if (className) node.className = className;
  return node;
}
function icon(name, className='icon') {
  const svg = document.createElementNS('http://www.w3.org/2000/svg','svg');
  svg.setAttribute('class',className); svg.setAttribute('aria-hidden','true');
  const use = document.createElementNS('http://www.w3.org/2000/svg','use');
  use.setAttribute('href','#i-'+name); svg.append(use); return svg;
}
function bytes(value) {
  const v = Math.max(0,Number(value)||0);
  if (!v) return '0 o';
  const n = Math.min(4,Math.floor(Math.log(v)/Math.log(1024)));
  return new Intl.NumberFormat('fr-FR',{maximumFractionDigits:n?1:0}).format(v/1024**n)+' '+['o','Kio','Mio','Gio','Tio'][n];
}
function date(value) {
  const d = new Date(value);
  return Number.isNaN(d.getTime()) ? String(value || 'Date inconnue') : new Intl.DateTimeFormat('fr-FR',{dateStyle:'medium',timeStyle:'short'}).format(d);
}
function note(text,error=false) {
  clearTimeout(toastTimer); $('noticeText').textContent=text;
  $('notice').classList.remove('hidden'); $('notice').classList.toggle('error',error);
  if (!error) toastTimer=setTimeout(()=>$('notice').classList.add('hidden'),7000);
}
function inlineError(id,text) { $(id).textContent=text; $(id).classList.toggle('hidden',!text); }
async function api(path,body) {
  const headers={'Content-Type':'application/json'};
  if(token) headers.Authorization='Bearer '+token;
  let response;
  try { response=await fetch(path,{method:body===undefined?'GET':'POST',headers,body:body===undefined?undefined:JSON.stringify(body)}); }
  catch { throw Error('Connexion au serveur impossible. Vérifiez votre connexion puis réessayez.'); }
  let data;
  try {data=await response.json();} catch {throw Error('Le serveur a renvoyé une réponse inattendue. Réessayez dans un instant.');}
  if(response.status===401 && path!=='/auth/login') logout(false);
  if(!response.ok) throw Error(data.detail || 'Une erreur est survenue ('+response.status+').');
  return data;
}
async function busy(button,operation,errorTarget) {
  if(button.disabled) return;
  button.disabled=true;button.classList.add('is-busy');button.setAttribute('aria-busy','true');
  try { if(errorTarget) inlineError(errorTarget,''); await operation(); }
  catch(e) {if(errorTarget) inlineError(errorTarget,e.message); else note(e.message,true);}
  finally {button.disabled=false;button.classList.remove('is-busy');button.removeAttribute('aria-busy');}
}
function setView(name,focus=false) {
  if(!views[name]) name='overview';currentView=name;
  document.querySelectorAll('.view').forEach(v=>v.classList.toggle('hidden',v.id!=='view-'+name));
  document.querySelectorAll('[data-view]').forEach(button=>{
    const active=button.dataset.view===name;
    button.classList.toggle('active',active);
    if(active)button.setAttribute('aria-current','page');else button.removeAttribute('aria-current');
  });
  $('pageTitle').textContent=views[name][0];$('breadcrumb').textContent=views[name][0];
  $('pageEyebrow').textContent=views[name][1];$('pageDescription').textContent=views[name][2];
  if(location.hash!=='#'+name) window.history.replaceState(null,'','#'+name);
  if(focus){window.scrollTo(0,0);$('pageTitle').focus({preventScroll:true});}
  if(name==='analysis'&&analysisStale&&token){analysisStale=false;analyze().catch(e=>{analysisStale=true;note(e.message,true);});}
}
function show(logged) {
  $('auth').classList.toggle('hidden',logged);$('app').classList.toggle('hidden',!logged);
  document.querySelector('.skip-link').href=logged?'#pageTitle':'#email';
}
function logout(announce=true) {
  token='';sessionStorage.removeItem('disk-token');plan=null;analysisStale=false;clearInterval(expiryTimer);
  if($('preview').open)$('preview').close();
  show(false);$('accountEmail').textContent='';$('inventory').replaceChildren(empty('Une nouvelle analyse vous attend.','Connectez-vous et lancez une analyse pour explorer le stockage.'));
  $('history').replaceChildren();$('recentHistory').replaceChildren();$('metrics').replaceChildren();
  historyRows=[];actionCatalog=[];$('dashboardData').classList.add('hidden');$('dashboardLoading').classList.remove('hidden');
  window.scrollTo(0,0);if(announce)note('Vous êtes déconnecté.');
}
function badge(text,tone=''){return el('span',text,'badge '+tone);}
function empty(title,description){const box=el('div',undefined,'empty-state'),symbol=el('span',undefined,'empty-icon');symbol.append(icon('folder'));box.append(symbol,el('h3',title),el('p',description));return box;}
function technical(title,data){const d=el('details',undefined,'technical-details');d.append(el('summary',title),el('pre',typeof data==='string'?data:JSON.stringify(data,null,2)));return d;}
function panel(title,subtitle){const section=el('section',undefined,'panel'),heading=el('div',undefined,'section-heading'),copy=el('div');copy.append(el('h2',title));if(subtitle)copy.append(el('p',subtitle,'muted'));heading.append(copy);section.append(heading);return section;}

async function refresh() {
  if(refreshing)return;refreshing=true;
  try {
    const results=await Promise.allSettled([api('/disks/stats'),api('/disks/history')]);
    if(!token)return;
    if(results[0].status==='fulfilled'){renderStats(results[0].value);$('dashboardData').classList.remove('hidden');$('dashboardLoading').classList.add('hidden');}
    else {if($('dashboardData').classList.contains('hidden')){$('dashboardLoading').replaceChildren(el('p',results[0].reason.message));}note(results[0].reason.message,true);}
    if(results[1].status==='fulfilled'){historyRows=results[1].value;renderHistory();}
    else note(results[1].reason.message,true);
    if(results[0].status==='fulfilled')$('updatedAt').textContent='Mis à jour à '+new Intl.DateTimeFormat('fr-FR',{hour:'2-digit',minute:'2-digit'}).format(new Date());
  } finally {refreshing=false;}
}
function renderStats(s) {
  const percent=Math.min(100,Math.max(0,Number(s.use_percent)||0)),used=Number(s.used)||0,free=Number(s.free)||0,total=Number(s.total)||0,reserved=Number(s.reserved)||0;
  $('usagePercent').textContent=new Intl.NumberFormat('fr-FR',{maximumFractionDigits:1}).format(percent)+' %';
  $('storageRing').style.setProperty('--percent',percent);
  const high=percent>=90,watch=percent>=80;
  $('storageRing').style.setProperty('--ring',high?'#b75a45':watch?'#bc9446':'#338a6b');
  $('healthBadge').textContent=high?'À libérer':watch?'À surveiller':'Espace disponible';
  $('healthBadge').className='badge '+(high?'danger':watch?'caution':'');
  $('healthTitle').textContent=high?'Un peu d’air serait bienvenu.':watch?'Gardons un œil dessus.':'De la place pour avancer.';
  $('availableSpace').textContent=bytes(free);$('usedSpace').textContent=bytes(used);$('freeSpace').textContent=bytes(free);$('reservedSpace').textContent=bytes(reserved);
  $('reservedLegend').classList.toggle('hidden',!reserved);$('totalSpace').textContent=bytes(total)+' de capacité totale';
  $('usedBar').style.width=(total?used/total*100:0)+'%';$('reservedBar').style.width=(total?reserved/total*100:0)+'%';
  const metricData=[['disk','Espace disponible',bytes(free),'Pour vos prochains projets'],['folder','Espace utilisé',bytes(used),'Sur '+bytes(total)+' au total'],['file','Inodes disponibles',new Intl.NumberFormat('fr-FR',{notation:'compact',maximumFractionDigits:1}).format(s.inodes_free||0),'Entrées de fichiers disponibles'],['shield','Nettoyage contrôlé','Aperçu requis','Vous confirmez chaque action']];
  $('metrics').replaceChildren(...metricData.map(([symbol,label,value,sub])=>{const c=el('div',undefined,'metric-card');c.append(icon(symbol),el('div',value,'metric'),el('div',label,'metric-label'),el('div',sub,'metric-sub'));return c;}));
  const summary=s.docker?.summary;
  if(!Array.isArray(summary)){$('dockerSummary').replaceChildren(el('p',s.docker?.error||'Inventaire Docker indisponible.','muted'));return;}
  const names={'Images':'Images','Containers':'Conteneurs','Local Volumes':'Volumes','Build Cache':'Cache de build'};
  $('dockerSummary').replaceChildren(...summary.map(row=>{const card=el('div',undefined,'docker-stat');card.append(el('h3',names[row.Type]||row.Type),el('strong',row.Size||'—'),el('small',(row.TotalCount??'—')+' éléments · '+(row.Active??'—')+' actifs'));return card;}));
}
function renderHistory() {
  $('historyCount').textContent=historyRows.length+' entrées récentes';
  function rows(target,items,details){target.replaceChildren();if(!items.length){target.append(empty('Tout commence ici.','Vos nettoyages et leurs résultats apparaîtront dans cet historique.'));return;}
    for(const item of items){
      const row=el('article',undefined,'activity-row'),status=el('span',undefined,'activity-status '+(item.status==='ok'?'':'caution'));status.append(icon(item.status==='ok'?'check':'info'));
      const body=el('div',undefined,'activity-body'),title=el('div',undefined,'activity-title');title.append(el('strong',actionNames[item.action]||item.action),badge(statuses[item.status]||item.status,item.status==='ok'?'':'caution'));
      const meta=el('div',undefined,'activity-meta');meta.append(el('time',date(item.created_at)),el('span','·'),el('span',bytes(item.space_freed_bytes)+' libérés'));body.append(title,meta);
      if(details){const d=el('details',undefined,'activity-details');d.append(el('summary','Voir le compte rendu'));let data;try{data=JSON.parse(item.details);}catch{data=null;}
        if(Array.isArray(data?.steps)){for(const step of data.steps){const r=el('div',undefined,'step-row');r.append(el('strong',(step.ok?'✓ ':'! ')+(actionNames[step.step]||step.step)),el('span',step.error||'Étape terminée.'));if(step.output)r.append(technical('Sortie de la commande',step.output));d.append(r);}if(data.measurement)d.append(el('p',data.measurement,'field-help'));}
        else d.append(el('pre',item.details||'Aucun détail enregistré.'));body.append(d);
      }row.append(status,body);target.append(row);
    }
  }rows($('recentHistory'),historyRows.slice(0,3),false);rows($('history'),historyRows,true);
}

async function loadActions(){
  actionCatalog=await api('/disks/actions');
  $('actions').replaceChildren(...actionCatalog.map(action=>{
    const card=el('article',undefined,'action-card '+(action.action==='safe'?'featured':action.risk==='danger'?'sensitive':''));
    const top=el('div',undefined,'action-top'),symbol=el('span',undefined,'soft-icon');symbol.append(icon(action.risk==='danger'?'box':action.action==='logs'?'file':'spark'));
    top.append(symbol,badge(action.risk==='danger'?'Données sensibles':action.risk==='caution'?'À vérifier':action.action==='safe'?'Recommandé':'Caches uniquement',action.risk==='danger'?'danger':action.risk==='caution'?'caution':''));
    card.append(top,el('h3',action.title),el('p',action.description));
    const selection=['docker_containers','docker_volumes'].includes(action.action);
    const b=el('button',selection?'Choisir les ressources':'Voir l’aperçu','button '+(action.action==='safe'?'primary':'secondary'));b.type='button';
    b.onclick=()=>selection?setView('analysis',true):busy(b,()=>getPlan(action.action));card.append(b);return card;
  }));
}
async function getPlan(action,targets=[]) {
  const preview=await api('/disks/cleanup/preview',{action,targets});
  if(!token)return;plan=preview;const sensitive=['docker_containers','docker_volumes','docker_system_prune'].includes(plan.action);
  $('preview').classList.toggle('dialog-danger',sensitive);$('planTitle').textContent=actionNames[plan.action]||'Aperçu du nettoyage';
  $('planDescription').textContent=actionCatalog.find(a=>a.action===plan.action)?.description||'Vérifiez les ressources et confirmez votre choix.';
  const summary=$('planSummary');summary.replaceChildren(el('p',plan.action==='docker_system_prune'?'Docker supprimera les conteneurs arrêtés, réseaux inutilisés, images dangling et caches de build. Les volumes seront conservés.':'Seules les ressources admissibles selon la politique de nettoyage seront traitées.'));
  if(['docker_containers','docker_volumes'].includes(plan.action)){summary.prepend(el('p','Ces ressources seront supprimées définitivement. Vérifiez chaque cible avant de poursuivre.'));const list=el('ul');plan.targets.forEach(t=>list.append(el('li',t)));summary.append(list);}
  else if(plan.action!=='docker_system_prune')summary.append(el('p','Aucun volume ni conteneur ne sera supprimé.'));
  if(plan.details?.estimate)summary.append(el('p',plan.details.estimate.files+' fichiers admissibles · '+bytes(plan.details.estimate.bytes)+' estimés.'));
  if(plan.details?.builders)summary.append(el('p','Builders analysés : '+plan.details.builders.join(', ')));
  summary.append(el('p','Le gain réel dépend des données admissibles au moment de l’exécution.'));
  $('planDetails').textContent=JSON.stringify(plan,null,2);$('confirmText').textContent='Pour confirmer, recopiez ce texte :';
  $('confirmationHint').textContent=plan.confirmation;$('confirmation').value='';$('confirm').textContent=sensitive?'Confirmer la purge':'Confirmer le nettoyage';$('confirm').disabled=true;
  $('preview').querySelector('details').open=false;inlineError('planError','');
  clearInterval(expiryTimer);updateExpiry();expiryTimer=setInterval(updateExpiry,1000);$('preview').showModal();
}
function updateExpiry(){if(!plan)return;const remaining=Math.max(0,plan.expires-Math.floor(Date.now()/1000));$('planExpiry').textContent=remaining?'Aperçu valable encore '+Math.floor(remaining/60)+' min '+String(remaining%60).padStart(2,'0')+' s.':'Cet aperçu a expiré. Fermez-le et préparez-en un nouveau.';validateConfirmation();}
function validateConfirmation(){$('confirm').disabled=executionBusy||!plan||plan.expires<=Date.now()/1000||$('confirmation').value!==plan.confirmation;}
function closePreview(){if(executionBusy)return;$('preview').close();clearInterval(expiryTimer);plan=null;}

async function analyze(){
  $('analysisProgress').classList.remove('hidden');
  try{const data=await api('/disks/analysis');if(!token)return;renderAnalysis(data);note('Analyse terminée. Votre inventaire est prêt.');}
  finally{$('analysisProgress').classList.add('hidden');}
}
function renderAnalysis(data){
  const inventory=$('inventory');inventory.replaceChildren();
  const noteBox=el('div',undefined,'info-banner');noteBox.append(icon('info'),el('p',data.note||'Un volume détaché peut contenir des données importantes.'));inventory.append(noteBox);
  for(const [title,action,rows,idField] of [['Conteneurs arrêtés','docker_containers',data.docker?.containers,'ID'],['Volumes détachés','docker_volumes',data.docker?.unattached_volumes,'Name']]){
    const box=panel(title,action==='docker_volumes'?'Un volume détaché n’est pas nécessairement abandonné.':'Seuls les conteneurs arrêtés peuvent être sélectionnés.');
    if(!Array.isArray(rows)){box.append(el('p',rows?.error||'Inventaire indisponible.','form-error'));inventory.append(box);continue;}
    const eligible=action==='docker_containers'?rows.filter(r=>/^(Exited|Created|Dead)/.test(r.Status||r.State||'')):rows;
    box.querySelector('.section-heading').append(badge(eligible.length+' éléments','neutral'));
    if(!eligible.length){box.append(empty('Aucune ressource à sélectionner.','Les ressources actives sont conservées.'));inventory.append(box);continue;}
    const choices=[],list=el('div',undefined,'resource-list'),count=el('span','Aucune sélection'),button=el('button','Vérifier la sélection','button danger-button');button.disabled=true;
    const allRow=el('label',undefined,'resource-row'),allCheck=el('input');allCheck.type='checkbox';allCheck.setAttribute('aria-label','Tout sélectionner');
    allRow.append(allCheck,el('span','Tout sélectionner','resource-info'));list.append(allRow);
    const updateSelection=()=>{const n=choices.filter(c=>c.checked).length;allCheck.checked=n===choices.length;allCheck.indeterminate=n>0&&n<choices.length;count.textContent=n?n+' ressource'+(n>1?'s':'')+' sélectionnée'+(n>1?'s':''):'Aucune sélection';button.disabled=n===0;};
    allCheck.onchange=()=>{choices.forEach(c=>c.checked=allCheck.checked);updateSelection();};
    for(const item of eligible){const row=el('label',undefined,'resource-row'),check=el('input');check.type='checkbox';check.value=item[idField];check.setAttribute('aria-label','Sélectionner '+(item.Names||item[idField]));choices.push(check);
      const info=el('span',undefined,'resource-info');info.append(el('strong',item.Names||item.Name||item.ID));if(item.ID)info.append(el('code',item.ID));
      row.append(check,info,badge(item.Status||item.State||item.Driver||'local','neutral'));list.append(row);
      check.onchange=updateSelection;
    }
    button.onclick=()=>busy(button,()=>getPlan(action,choices.filter(c=>c.checked).map(c=>c.value)));
    const footer=el('div',undefined,'selection-footer');footer.append(count,button);box.append(list,footer);inventory.append(box);
  }
  const directories=panel('Ce qui occupe votre disque','Tailles allouées · Le parcours reste sur le même système de fichiers.');
  const rows=Array.isArray(data.directories)?data.directories:[],max=Math.max(1,...rows.map(r=>r.bytes||0));
  for(const dir of rows){if(dir.error)continue;const row=el('div',undefined,'directory-row'),body=el('div');body.append(el('code',dir.path));if(dir.partial)body.append(el('small','Mesure partielle · taille minimale'));const track=el('div',undefined,'mini-track'),fill=el('span');fill.style.width=Math.max(1,(dir.bytes||0)/max*100)+'%';track.append(fill);body.append(track);row.append(icon('folder'),body,el('strong',bytes(dir.bytes)));directories.append(row);}
  const errors=rows.filter(r=>r.error);if(errors.length){const warning=el('div',undefined,'info-banner warning');warning.append(icon('info'),el('p',errors.length+' zones n’ont pas pu être entièrement analysées. Les tailles correspondantes sont partielles.'));directories.append(warning,technical('Consulter les limites du scan',errors));}
  if(!rows.length)directories.append(empty('Aucune mesure disponible.','Relancez l’analyse dans un instant.'));inventory.append(directories);
  const builders=panel('Caches de construction','Les couches partagées ne doivent pas être additionnées aux autres tailles Docker.');
  for(const b of data.builders||[]){const row=el('div',undefined,'builder-row'),copy=el('div');copy.append(el('strong',b.builder||'Builder inconnu'),el('p',b.error||((b.records?.length||0)+' enregistrements de cache')));row.append(copy,badge(b.error?'Indisponible':bytes(b.reclaimable_unshared_bytes||0)+' récupérables',b.error?'caution':'neutral'));builders.append(row);}
  builders.append(technical('Inventaire Docker détaillé',{builders:data.builders,images:data.docker?.dangling_images,containers:data.docker?.containers}));inventory.append(builders);
}

async function loadSettings(){
  const results=await Promise.allSettled([api('/admin/policy'),api('/admin/cronicle/config')]);if(!token)return;
  if(results[0].status==='fulfilled'){const p=results[0].value;$('enabled').checked=p.enabled;$('threshold').value=p.threshold;$('interval').value=p.interval_minutes;}else note(results[0].reason.message,true);
  if(results[1].status==='fulfilled'){const c=results[1].value;$('cronUrl').value=c.url;$('cronStatus').textContent=c.api_key_set?'Configuré':'À connecter';$('cronStatus').className='badge '+(c.api_key_set?'':'neutral');}else note(results[1].reason.message,true);
}
async function init(){
  const me=await api('/auth/me');if(!token)return;$('accountEmail').textContent=me.email;$('avatar').textContent=me.email?.charAt(0).toUpperCase()||'A';
  show(true);setView(location.hash.slice(1)||'overview');
  await Promise.allSettled([refresh(),loadActions().catch(e=>note(e.message,true)),loadSettings()]);
}
document.querySelectorAll('[data-view]').forEach(button=>button.onclick=()=>setView(button.dataset.view,true));
document.querySelectorAll('[data-prepare]').forEach(button=>button.onclick=()=>busy(button,()=>getPlan(button.dataset.prepare)));
window.addEventListener('hashchange',()=>{if(token)setView(location.hash.slice(1),true);});
$('togglePassword').onclick=()=>{const visible=$('password').type==='password';$('password').type=visible?'text':'password';$('togglePassword').setAttribute('aria-label',visible?'Masquer le mot de passe':'Afficher le mot de passe');$('togglePassword').setAttribute('aria-pressed',String(visible));};
$('loginForm').onsubmit=e=>{e.preventDefault();busy(e.submitter,async()=>{const data=await api('/auth/login',{email:$('email').value.trim(),password:$('password').value});token=data.token;sessionStorage.setItem('disk-token',token);$('password').value='';$('password').type='password';$('togglePassword').setAttribute('aria-pressed','false');$('togglePassword').setAttribute('aria-label','Afficher le mot de passe');await init();},'loginError');};
$('logout').onclick=()=>logout();$('mobileLogout').onclick=()=>logout();$('dismissNotice').onclick=()=>$('notice').classList.add('hidden');
$('refresh').onclick=e=>busy(e.currentTarget,refresh);$('analyze').onclick=e=>busy(e.currentTarget,analyze);
$('cancel').onclick=closePreview;$('closePreview').onclick=closePreview;
$('preview').addEventListener('cancel',e=>{e.preventDefault();closePreview();});
$('confirmation').oninput=validateConfirmation;
$('confirm').onclick=async()=>{
  if($('confirm').disabled||!plan)return;
  await busy($('confirm'),async()=>{
    executionBusy=true;$('cancel').disabled=true;$('closePreview').disabled=true;$('confirmation').disabled=true;clearInterval(expiryTimer);
    try{const result=await api('/disks/cleanup/execute',{plan_id:plan.id,confirmation:$('confirmation').value});analysisStale=true;$('preview').close();plan=null;const measured=Number(result.freed)||0,reported=Number(result.reported_freed)||0;const message=!result.ok?'Nettoyage partiel : consultez le compte rendu.':measured?'Espace libre augmenté de '+bytes(measured)+' (mesure avant/après).':reported?'Pas de hausse nette mesurée ; les commandes signalent '+bytes(reported)+' récupérés.':'Nettoyage exécuté, sans hausse nette d’espace mesurée.';note(message,!result.ok);setView('activity',true);await refresh();}
    finally{executionBusy=false;$('cancel').disabled=false;$('closePreview').disabled=false;$('confirmation').disabled=false;}
  },'planError');validateConfirmation();
};
$('policyForm').onsubmit=e=>{e.preventDefault();busy(e.submitter,async()=>{await api('/admin/policy',{enabled:$('enabled').checked,threshold:Number($('threshold').value),interval_minutes:Number($('interval').value)});note('Vos préférences de surveillance sont enregistrées.');});};
$('cronForm').onsubmit=e=>{e.preventDefault();busy(e.submitter,async()=>{await api('/admin/cronicle/save',{url:$('cronUrl').value,api_key:$('cronKey').value});$('cronKey').value='';$('cronStatus').textContent='Configuré';$('cronStatus').className='badge';note('La configuration Cronicle est enregistrée.');});};
$('syncCron').onclick=e=>busy(e.currentTarget,async()=>{const result=await api('/admin/cronicle/redeploy',{}),rows=result.results||[],ok=rows.filter(r=>r.ok).length;const box=$('cronResults');box.classList.remove('hidden');box.replaceChildren(...rows.map(r=>{const row=el('div',undefined,'step-row');row.append(el('strong',(r.ok?'✓ ':'! ')+r.title));if(r.error)row.append(el('p',r.error));return row;}));note(ok+' tâche'+(ok>1?'s':'')+' synchronisée'+(ok>1?'s':'')+' sur '+rows.length+'.',ok!==rows.length);});
if(token)init().catch(e=>note(e.message,true));else show(false);
