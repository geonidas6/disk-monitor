'use strict';
const $ = id => document.getElementById(id);
const views = {
  overview: ['Vue d’ensemble', 'VOTRE SERVEUR, EN UN COUP D’ŒIL', 'L’essentiel pour garder un stockage en bonne santé.'],
  activity: ['Activité', 'CHAQUE ACTION LAISSE UNE TRACE', 'Retrouvez les résultats et les détails de vos nettoyages.'],
  settings: ['Paramètres', 'À VOTRE RYTHME', 'Configurez la surveillance et la planification du serveur.']
};
const actionNames = { safe: 'Nettoyage prudent complet', docker_prune: 'Nettoyage prudent complet', batch: 'Suppression de la sélection', backup_file: 'Sauvegarde', docker_builder: 'Caches de construction Docker', docker_builder_prune_all: 'Purger tout le cache de build Docker', docker_images: 'Images Docker anciennes', docker_image: 'Image Docker dangling', docker_system_prune: 'Docker system prune', docker_system_prune_all: 'Docker system prune --all', npm: 'Cache npm', pip: 'Cache pip', logs: 'Journaux archivés', docker_containers: 'Conteneur arrêté', docker_volumes: 'Volume détaché', directory: 'Dossier lourd', cronicle_redeploy: 'Synchronisation Cronicle' };
const statuses = {ok:'Terminé',partial:'Partiel',error:'Échec',running:'En cours',interrupted:'Interrompu'};
let token = sessionStorage.getItem('disk-token') || '', plan = null, currentView = 'overview';
let historyRows = [], actionCatalog = [], refreshing = false, expiryTimer = null, toastTimer = null, executionBusy = false;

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
}
function show(logged) {
  $('auth').classList.toggle('hidden',logged);$('app').classList.toggle('hidden',!logged);
  document.querySelector('.skip-link').href=logged?'#pageTitle':'#email';
}
function logout(announce=true) {
  token='';sessionStorage.removeItem('disk-token');plan=null;clearInterval(expiryTimer);
  if($('preview').open)$('preview').close();
  show(false);$('accountEmail').textContent='';$('inventory').replaceChildren(empty('Lancez une analyse pour examiner le stockage.','Aucune suppression ne démarre sans votre confirmation.'));$('analysisResults').classList.add('hidden');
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
  const quick=['docker_images','docker_system_prune','docker_system_prune_all','docker_builder_prune_all','npm','pip','logs'];
  $('actions').replaceChildren(...actionCatalog.filter(action=>quick.includes(action.action)).map(action=>{
    const b=el('button',undefined,'quick-action '+(action.risk==='danger'?'quick-action-danger':''));b.type='button';
    b.append(el('strong',action.title),el('small',action.description));b.onclick=()=>busy(b,()=>getPlan(action.action));return b;
  }));
}
function commandFor(action,targets=[]){
  const target=targets[0]||'';
  if(action==='docker_containers')return 'docker container rm '+target;
  if(action==='docker_volumes')return 'docker volume rm '+target;
  if(action==='docker_image')return 'docker image rm '+target;
  if(action==='backup_file')return 'rm -- ' + "'"+target.replaceAll("'","'\\''")+"'";
  if(action==='directory'){const path='/host'+target;return 'rm -rf -- '+"'"+path.replaceAll("'","'\\''")+"'";}
  if(action==='docker_builder')return 'docker buildx prune --builder '+(target||'<tous les builders locaux>')+' --all --force --filter until=24h';
  return ({safe:'docker buildx prune + docker image prune + nettoyage des caches npm/pip + vacuum des journaux',docker_prune:'docker buildx prune + docker image prune + nettoyage des caches npm/pip + vacuum des journaux',docker_images:'docker image prune --force --filter until=168h',docker_system_prune:'docker system prune --force',docker_system_prune_all:'docker system prune --all --force',docker_builder_prune_all:'docker builder prune --all --force',npm:'nettoyage contrôlé du cache npm',pip:'nettoyage contrôlé du cache pip',logs:'journalctl --vacuum-size=200M'})[action]||action;
}
async function getPlan(action,targets=[],items=[]) {
  const preview=await api('/disks/cleanup/preview',{action,targets,items});
  if(!token)return;plan=preview;const sensitive=['batch','directory','backup_file','docker_containers','docker_volumes','docker_image','docker_system_prune','docker_system_prune_all','docker_builder_prune_all'].includes(plan.action);
  $('preview').classList.toggle('dialog-danger',sensitive);$('planTitle').textContent=actionNames[plan.action]||'Aperçu du nettoyage';
  $('planDescription').textContent=plan.action==='directory'?'Suppression récursive définitive du dossier mesuré sur l’hôte. Vérifiez le chemin exact.':actionCatalog.find(a=>a.action===plan.action)?.description||'Vérifiez les ressources et confirmez votre choix.';
  const summary=$('planSummary');summary.replaceChildren(el('p',plan.action==='batch'?'Les ressources sélectionnées seront traitées une par une après une nouvelle vérification. Le résultat de chaque commande sera affiché.':plan.action==='docker_system_prune_all'?'Docker supprimera les ressources inutilisées et toutes les images non utilisées. Les volumes seront conservés.':plan.action==='docker_builder_prune_all'?'Docker supprimera tout le cache de build inutilisé du builder par défaut. Les images, conteneurs, volumes et fichiers du projet seront conservés.':'Seules les ressources admissibles selon la politique de nettoyage seront traitées.'));
  if(plan.action==='batch'){const list=el('ul');for(const item of plan.items||[])list.append(el('li',(actionNames[item.action]||item.action)+' · '+item.target));summary.append(list);}
  if(['directory','backup_file','docker_containers','docker_volumes','docker_image'].includes(plan.action)){summary.prepend(el('p',plan.action==='backup_file'?'Cette sauvegarde sera supprimée définitivement. Sa restauration ne sera plus possible.':'Cette cible sera supprimée définitivement. Vérifiez le chemin ou la ressource avant de poursuivre.'));const list=el('ul');plan.targets.forEach(t=>list.append(el('li',t)));summary.append(list);}
  else if(!['batch','docker_system_prune','docker_system_prune_all','docker_builder_prune_all'].includes(plan.action))summary.append(el('p','Aucun volume ni conteneur ne sera supprimé.'));
  if(plan.details?.estimate)summary.append(el('p',plan.details.estimate.files+' fichiers admissibles · '+bytes(plan.details.estimate.bytes)+' estimés.'));
  if(plan.details?.builders)summary.append(el('p','Builders analysés : '+plan.details.builders.join(', ')));
  summary.append(el('p','Le gain réel dépend des données admissibles au moment de l’exécution.'));
  $('planDetails').textContent=JSON.stringify(plan,null,2);$('confirmText').textContent='Pour confirmer, recopiez ce texte :';
  $('terminalCommand').textContent=plan.action==='batch'?(plan.items||[]).map(item=>'$ '+commandFor(item.action,[item.target])).join('\n'):'$ '+commandFor(plan.action,plan.targets);$('terminalResult').textContent='En attente de confirmation…';
  $('confirmationHint').textContent=plan.confirmation;$('copyConfirmation').disabled=false;$('copyStatus').textContent='';$('confirmation').value='';$('confirm').textContent='Exécuter la commande';$('confirm').disabled=true;
  $('preview').querySelector('details').open=false;inlineError('planError','');
  clearInterval(expiryTimer);updateExpiry();expiryTimer=setInterval(updateExpiry,1000);$('preview').showModal();
}
function updateExpiry(){if(!plan)return;const remaining=Math.max(0,plan.expires-Math.floor(Date.now()/1000));$('planExpiry').textContent=remaining?'Aperçu valable encore '+Math.floor(remaining/60)+' min '+String(remaining%60).padStart(2,'0')+' s.':'Cet aperçu a expiré. Fermez-le et préparez-en un nouveau.';validateConfirmation();}
function validateConfirmation(){$('confirm').disabled=executionBusy||!plan||plan.expires<=Date.now()/1000||$('confirmation').value!==plan.confirmation;}
function closePreview(){if(executionBusy)return;$('preview').close();clearInterval(expiryTimer);plan=null;}

async function analyze(){
  $('analysisProgress').classList.remove('hidden');
  $('analyze').disabled=true;
  try{const data=await api('/disks/analysis');if(!token)return;renderAnalysis(data);note('Analyse terminée. Votre inventaire est prêt.');}
  catch(e){note(e.message,true);throw e;}
  finally{$('analysisProgress').classList.add('hidden');$('analyze').disabled=false;}
}
function renderAnalysis(data){
  const inventory=$('inventory');inventory.replaceChildren();$('analysisResults').classList.remove('hidden');$('analysisNote').textContent=data.note||'Les projets sont identifiés par les métadonnées Docker disponibles ; une configuration de projet peut exister sans conteneur associé.';
  const rows=[];
  const containers=data.docker?.containers;
  if(Array.isArray(containers))for(const item of containers.filter(r=>/^(Exited|Created|Dead)/.test(r.Status||r.State||''))){const labels=String(item.Labels||'');const project=labels.match(/(?:^|,)com\.docker\.compose\.project=([^,]+)/)?.[1];rows.push({kind:'docker_containers',title:(item.Names||item.ID||'Conteneur'),detail:(item.ID||'')+' · '+(item.Status||item.State||'arrêté'),bytes:item.size_bytes||0,targets:[item.ID],risk:true,tags:[['Arrêté','caution'],[project?'Projet Compose · '+project:'Aucun projet Compose détecté','neutral'],['Suppression à vérifier','danger']]});}
  else inventory.append(el('p',containers?.error||'Inventaire des conteneurs indisponible.','form-error'));
  const volumes=data.docker?.unattached_volumes;
  if(Array.isArray(volumes))for(const item of volumes){const labels=typeof item.Labels==='object'?item.Labels:{};const project=labels['com.docker.compose.project'];rows.push({kind:'docker_volumes',title:item.Name||'Volume',detail:(item.Driver||'local')+' · détaché, contenu à vérifier',bytes:item.size_bytes||0,targets:[item.Name],risk:true,tags:[['Détaché · données à vérifier','danger'],[project?'Projet Compose · '+project:'Aucun projet Compose détecté','neutral']]});}
  else inventory.append(el('p',volumes?.error||'Inventaire des volumes indisponible.','form-error'));
  const images=data.docker?.dangling_images;
  if(Array.isArray(images))for(const item of images){
    const id=String(item.ID||'').replace(/^sha256:/,'');if(!id)continue;
    const users=Array.isArray(item.used_by)?item.used_by:[];
    const known=item.usage_known===true;
    const used=users.length>0;
    const name=item.Repository&&item.Repository!=='<none>'?item.Repository+(item.Tag&&item.Tag!=='<none>'?':'+item.Tag:''):'Image sans tag · '+id.slice(0,12);
    const tags=used?users.map(user=>['Utilisée par '+(user.name||String(user.id||'').slice(0,12))+' ('+(user.status||'état inconnu')+')','danger']):known?[['Aucun conteneur associé','neutral']]:[['Usage Docker impossible à vérifier','danger']];
    for(const user of users){const container=Array.isArray(containers)?containers.find(row=>row.ID===user.id):null;const project=String(container?.Labels||'').match(/(?:^|,)com\.docker\.compose\.project=([^,]+)/)?.[1];if(project)tags.push(['Projet Compose · '+project,'caution']);}
    tags.push(['Usage par un fichier de projet non vérifiable','caution'],['Récupération après suppression non garantie','caution']);
    rows.push({kind:'docker_image',title:name,detail:id+' · image sans tag',bytes:item.size_bytes||0,targets:[id],risk:true,readonly:used||!known,readonlyLabel:used?'Utilisée':'À vérifier',tags});
  }
  else inventory.append(el('p',images?.error||'Inventaire des images indisponible.','form-error'));
  for(const item of data.backups||[])if(item.path){const tags=[['Sauvegarde · '+(item.project||'projet inconnu'),'caution']];if(item.system)tags.push([item.latest?'Copie système la plus récente':'Ancienne copie système',item.latest?'danger':'neutral']);tags.push(['Restauration perdue après suppression','danger']);rows.push({kind:'backup_file',title:item.label||'Sauvegarde',detail:item.path+' · '+date((item.modified||0)*1000),bytes:item.bytes||0,targets:[item.path],risk:true,tags});}
  for(const builder of data.builders||[])if(builder.builder)rows.push({kind:'docker_builder',title:'Cache · '+builder.builder,detail:builder.error||'Cache inutilisé depuis plus de 24 h',bytes:builder.reclaimable_unshared_bytes||0,targets:[builder.builder],risk:false,disabled:!!builder.error,tags:[['Cache de build','neutral'],['Pas une image ou un volume','neutral']]});
  const dirs=Array.isArray(data.directories)?data.directories:[];
  const scanRoots=new Set(['/tmp','/opt','/root','/var/lib','/var/log']);
  const protectedDirs=new Map([['/opt/disk-monitor','Application en cours'],['/root/.ssh','Clés d’accès protégées'],['/var/lib/docker','Géré par Docker'],['/var/lib/containerd','Géré par containerd'],['/var/lib/systemd','Répertoire système protégé'],['/var/lib/dpkg','Base des paquets système'],['/var/lib/apt','Données APT système'],['/var/lib/ucf','Données système protégées'],['/var/log/journal','Géré par journald']]);
  for(const dir of dirs.filter(r=>!r.error&&r.path&&!scanRoots.has(r.path))){const protection=protectedDirs.get(dir.path);rows.push({kind:'directory',title:dir.path,detail:protection|| (dir.partial?'Mesure partielle · revalidation requise':'Suppression définitive · confirmer le chemin'),bytes:dir.bytes||0,targets:[dir.path],risk:true,readonly:!!protection,tags:[[protection?'Protégé':'Dossier à vérifier',protection?'neutral':'danger'],['Usage par un projet non vérifiable','caution']]});}
  rows.sort((a,b)=>b.bytes-a.bytes);$('analysisCount').textContent=rows.length+' éléments';
  if(!rows.length)inventory.append(empty('Rien à nettoyer ici.','L’analyse n’a trouvé aucune ressource supprimable.'));
  const selection=el('div',undefined,'selection-footer');const selectionCount=el('span','0 ressource sélectionnée');const selectionButton=el('button','Exécuter la sélection','button danger-button');selectionButton.type='button';selectionButton.disabled=true;const selected=[];selectionButton.onclick=()=>getPlan('batch',[],selected.map(x=>({...x})));selection.append(selectionCount,selectionButton);
  for(const item of rows){const row=el('article',undefined,'scan-row'),body=el('div',undefined,'scan-copy');body.append(el('strong',item.title),el('small',item.detail));if(item.tags?.length){const tags=el('div',undefined,'scan-tags');for(const [text,tone] of item.tags)tags.append(badge(text,tone));body.append(tags);}const actions=el('div',undefined,'scan-actions');actions.append(el('strong',bytes(item.bytes),'scan-size'));row.append(icon(item.kind==='directory'?'folder':item.kind==='docker_volumes'?'box':'spark'),body,actions);
    const checkbox=document.createElement('input');checkbox.type='checkbox';checkbox.className='scan-select';checkbox.setAttribute('aria-label','Sélectionner '+item.title);checkbox.disabled=!!(item.disabled||item.readonly);checkbox.onchange=()=>{if(checkbox.checked){if(selected.length>=100){checkbox.checked=false;note('La sélection est limitée à 100 éléments.',true);return;}selected.push({action:item.kind,target:item.targets[0]});}else{const index=selected.findIndex(x=>x.action===item.kind&&x.target===item.targets[0]);if(index>=0)selected.splice(index,1);}const count=selected.length;selectionCount.textContent=count+' ressource'+(count===1?'':'s')+' sélectionnée'+(count===1?'':'s');selectionButton.textContent=count?'Exécuter la sélection ('+count+')':'Exécuter la sélection';selectionButton.disabled=!count;};row.prepend(checkbox);
    if(item.readonly)actions.append(badge(item.readonlyLabel||'Protégé','neutral'));
    else {const button=el('button',item.kind==='backup_file'?'Supprimer la sauvegarde':'Ouvrir le terminal','button '+(item.risk?'danger-button':'secondary'));button.type='button';button.disabled=!!item.disabled;button.onclick=()=>busy(button,()=>getPlan(item.kind,item.targets));actions.append(button);}
    inventory.append(row);
  }
  if(rows.length)inventory.append(selection);
  const warning=el('div',undefined,'info-banner warning');warning.append(icon('info'),el('p','La suppression d’un dossier est définitive et son contenu ne peut pas être restauré. Les répertoires Docker, containerd, systemd, APT et journald, les clés SSH et l’application en cours sont protégés.'));inventory.append(warning);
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
window.addEventListener('hashchange',()=>{if(token)setView(location.hash.slice(1),true);});
$('togglePassword').onclick=()=>{const visible=$('password').type==='password';$('password').type=visible?'text':'password';$('togglePassword').setAttribute('aria-label',visible?'Masquer le mot de passe':'Afficher le mot de passe');$('togglePassword').setAttribute('aria-pressed',String(visible));};
$('loginForm').onsubmit=e=>{e.preventDefault();busy(e.submitter,async()=>{const data=await api('/auth/login',{email:$('email').value.trim(),password:$('password').value});token=data.token;sessionStorage.setItem('disk-token',token);$('password').value='';$('password').type='password';$('togglePassword').setAttribute('aria-pressed','false');$('togglePassword').setAttribute('aria-label','Afficher le mot de passe');await init();},'loginError');};
$('logout').onclick=()=>logout();$('mobileLogout').onclick=()=>logout();$('dismissNotice').onclick=()=>$('notice').classList.add('hidden');
$('refresh').onclick=e=>busy(e.currentTarget,refresh);$('analyze').onclick=e=>busy(e.currentTarget,analyze);
$('cancel').onclick=closePreview;$('closePreview').onclick=closePreview;
$('preview').addEventListener('cancel',e=>{e.preventDefault();closePreview();});
$('confirmation').oninput=validateConfirmation;
$('copyConfirmation').onclick=async()=>{
  if(!plan||executionBusy)return;
  const phrase=plan.confirmation;
  try{
    if(navigator.clipboard?.writeText)await navigator.clipboard.writeText(phrase);
    else {
      const field=document.createElement('textarea');field.value=phrase;field.style.cssText='position:fixed;left:-9999px';document.body.append(field);field.select();
      try{if(!document.execCommand('copy'))throw Error('Copie indisponible');}finally{field.remove();}
    }
    $('copyStatus').textContent='Texte copié. Collez-le dans le champ ci-dessous.';
    $('confirmation').focus();
  }catch{ $('copyStatus').textContent='Copie impossible. Sélectionnez le texte et copiez-le manuellement.'; }
};
$('confirm').onclick=async()=>{
  if($('confirm').disabled||!plan)return;
  await busy($('confirm'),async()=>{
    executionBusy=true;$('cancel').disabled=true;$('closePreview').disabled=true;$('copyConfirmation').disabled=true;$('confirmation').disabled=true;clearInterval(expiryTimer);
    try{
      const result=await api('/disks/cleanup/execute',{plan_id:plan.id,confirmation:$('confirmation').value});
      const steps=result.details?.steps||[];
      const transcript=steps.map(s=>(s.ok?'✓ ':'✗ ')+(actionNames[s.step]||s.step)+'\n'+(s.output||s.error||'Terminé')).join('\n\n');
      const refreshInventory=!$('analysisResults').classList.contains('hidden');
      $('terminalResult').textContent=(result.ok?'[OK] ':'[ERREUR] ')+(result.ok?'Commande terminée.':'Certaines étapes ont échoué.')+'\nEspace libéré : '+bytes(result.freed)+'\n\n'+(transcript||JSON.stringify(result.details||{},null,2));
      plan=null;$('confirm').disabled=true;$('copyConfirmation').disabled=true;$('confirmation').value='';$('confirmationHint').textContent='Commande exécutée';$('copyStatus').textContent='';$('planExpiry').textContent='Consultez le résultat ci-dessus. L’historique est conservé dans Activité.';
      note(result.ok?'Commande terminée · '+bytes(result.freed)+' libérés.':'Commande partiellement exécutée. Consultez le terminal.',!result.ok);
      refresh().catch(e=>note(e.message,true));
      if(refreshInventory)window.setTimeout(()=>analyze().catch(()=>{}),0);
    }
    finally{executionBusy=false;$('cancel').disabled=false;$('closePreview').disabled=false;$('copyConfirmation').disabled=!plan;$('confirmation').disabled=false;}
  },'planError');validateConfirmation();
};
$('policyForm').onsubmit=e=>{e.preventDefault();busy(e.submitter,async()=>{await api('/admin/policy',{enabled:$('enabled').checked,threshold:Number($('threshold').value),interval_minutes:Number($('interval').value)});note('Vos préférences de surveillance sont enregistrées.');});};
$('cronForm').onsubmit=e=>{e.preventDefault();busy(e.submitter,async()=>{await api('/admin/cronicle/save',{url:$('cronUrl').value,api_key:$('cronKey').value});$('cronKey').value='';$('cronStatus').textContent='Configuré';$('cronStatus').className='badge';note('La configuration Cronicle est enregistrée.');});};
$('syncCron').onclick=e=>busy(e.currentTarget,async()=>{const result=await api('/admin/cronicle/redeploy',{}),rows=result.results||[],ok=rows.filter(r=>r.ok).length;const box=$('cronResults');box.classList.remove('hidden');box.replaceChildren(...rows.map(r=>{const row=el('div',undefined,'step-row');row.append(el('strong',(r.ok?'✓ ':'! ')+r.title));if(r.error)row.append(el('p',r.error));return row;}));note(ok+' tâche'+(ok>1?'s':'')+' synchronisée'+(ok>1?'s':'')+' sur '+rows.length+'.',ok!==rows.length);});
if(token)init().catch(e=>note(e.message,true));else show(false);
