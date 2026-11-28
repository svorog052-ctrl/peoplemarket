"use strict";
const el=id=>document.getElementById(id);
let session=null;
let busy=false;
let editing=null;
function status(s){el("status").textContent=s;}
async function api(path,data){
 const response=await fetch(path,{method:data===undefined?"GET":"POST",credentials:"same-origin",cache:"no-store",headers:data===undefined?{}:{"Content-Type":"application/json"},body:data===undefined?undefined:JSON.stringify(data)});
 if(!response.ok)throw new Error("HTTP "+response.status);
 return response.json();
}
function tag(event,name,index=1){return event.tags.find(t=>t[0]===name)?.[index]||"";}
function resetForm(){
 editing=null;el("publish").reset();el("form-heading").textContent="Новое тестовое объявление";
 el("submit-label").textContent="Подписать и опубликовать тест";el("cancel-edit").hidden=true;el("remove-photos-label").hidden=true;el("photo-status").textContent="";
}
function beginEdit(event){
 if(busy||!session)return;
 if(tag(event,"price",2)!=="RUB"||!/^\d{1,12}$/.test(tag(event,"price"))){status("Этот формат цены пока не поддерживается редактором.");return;}
 editing=event;el("photos").value="";el("remove-photos").checked=false;el("remove-photos-label").hidden=false;el("photo-status").textContent="Без новых файлов текущая галерея сохраняется.";el("title").value=tag(event,"title");el("city").value=tag(event,"location");
 el("price").value=tag(event,"price");el("description").value=event.content;
 el("form-heading").textContent="Редактирование объявления";el("submit-label").textContent="Подписать изменения";el("cancel-edit").hidden=false;
 el("title").focus();
}
function render(s){
 if(!s)resetForm();
 session=s;el("desk").hidden=!s;el("logout").hidden=!s;el("login").hidden=!!s;
 el("author").textContent=s?s.author:"";
 el("list").replaceChildren();
 if(s)for(const raw of s.listings){
  const event=JSON.parse(raw);
  const title=event.tags.find(t=>t[0]==="title")?.[1]||"Без названия";
  const article=document.createElement("article");
  const heading=document.createElement("strong");heading.textContent=title;
  const desc=document.createElement("p");desc.textContent=event.content;
  const edit=document.createElement("button");edit.type="button";edit.textContent="Редактировать";edit.addEventListener("click",()=>beginEdit(event));
  const remove=document.createElement("button");remove.type="button";remove.textContent="Удалить";remove.className="danger";
  remove.addEventListener("click",()=>action(async()=>{
   if(!session||!confirm("Подписать удаление этого объявления?"))return;
   const n=signer();if(await n.getPublicKey()!==session.author)throw new Error("Выберите тот же ключ");
   const signed=await n.signEvent({kind:5,created_at:Math.max(Math.floor(Date.now()/1000),event.created_at+1),tags:[["a","30402:"+session.author+":"+tag(event,"d")]],content:""});
   await api("/api/delete",{csrf:session.csrf,base:event.id,event:JSON.stringify(signed)});
   resetForm();await refresh();status("Подписанное удаление принято");
  }));
  const controls=document.createElement("div");controls.className="controls";controls.append(edit,remove);
  const gallery=document.createElement("div");gallery.className="gallery";
  for(const p of event.tags.filter(t=>t[0]==="pm-photo"&&/^[a-f0-9]{64}$/.test(t[2]))){
   const img=document.createElement("img");img.loading="lazy";img.alt="Фото объявления";img.src="/api/media/"+event.id+"/"+p[2];gallery.append(img);
  }
  article.append(heading,desc,gallery,controls);el("list").append(article);
 }
}
async function refresh(){try{render(await api("/api/me"));}catch{render(null);}}
function signer(){if(!window.nostr||typeof window.nostr.getPublicKey!=="function"||typeof window.nostr.signEvent!=="function")throw new Error("Нет расширения NIP-07. Не вводите секретный ключ на сайте.");return window.nostr;}
async function action(fn){if(busy)return;busy=true;try{await fn();}catch(e){status(String(e.message||"Операция отменена"));}finally{busy=false;}}
el("login").addEventListener("click",()=>action(async()=>{
 const n=signer();const author=await n.getPublicKey();
 if(!/^[a-f0-9]{64}$/.test(author))throw new Error("Некорректный публичный ключ");
 const c=await api("/api/challenge",{author});
 if(c.author!==author||c.target!==null||!(/^[a-f0-9]{64}$/.test(c.nonce))||!(/^[a-f0-9]{64}$/.test(c.audience))||c.expires-c.issued!==60)throw new Error("Некорректный запрос");
 const proof=await n.signEvent({kind:28080,created_at:c.issued,tags:[["pm-audience",c.audience],["pm-nonce",c.nonce],["pm-purpose","login"],["pm-target",""]],content:"PeopleMarket laboratory authorization v1"});
 await api("/api/login",{proof:JSON.stringify(proof)});await refresh();status(session?"Вход подтверждён":"Вход не подтверждён");
}));
el("logout").addEventListener("click",()=>action(async()=>{if(!session)return;await api("/api/logout",{csrf:session.csrf});render(null);status("Вы вышли");}));
el("cancel-edit").addEventListener("click",()=>{if(!busy)resetForm();});
el("publish").addEventListener("submit",e=>{e.preventDefault();action(async()=>{
 if(!session)return;
 const n=signer();if(await n.getPublicKey()!==session.author)throw new Error("Выберите тот же ключ");
 const title=el("title").value.trim(),city=el("city").value.trim(),price=el("price").value,description=el("description").value;
 if(!title||!city||!/^\d{1,12}$/.test(price))throw new Error("Проверьте поля");
 const previous=editing;
 const files=Array.from(el("photos").files);
 const clear=el("remove-photos").checked;
 if(files.length>8||files.some(f=>f.size>1048576)||files.reduce((n,f)=>n+f.size,0)>4*1048576)throw new Error("До 8 файлов, 1 МБ на файл, всего до 4 МБ");
 if(files.length&&clear)throw new Error("Выберите новые файлы или удаление галереи, но не оба действия");
 const tags=previous?previous.tags.filter(t=>!["title","location","price","status"].includes(t[0])&&(!(files.length||clear)||t[0]!=="pm-photo")):[["d",crypto.randomUUID()]];
 if(files.length){
  await api("/api/photo/reset",{csrf:session.csrf});
  const seen=new Set();
  for(let i=0;i<files.length;i++){
   status("Подготовка фото "+(i+1)+" из "+files.length);
   const encoded=await new Promise((resolve,reject)=>{const reader=new FileReader();reader.onload=()=>resolve(String(reader.result).split(",")[1]);reader.onerror=()=>reject(new Error("Не удалось прочитать фото"));reader.readAsDataURL(files[i]);});
   const p=(await api("/api/photo",{csrf:session.csrf,photo:encoded})).pair;
   if(!Array.isArray(p)||p.length!==2||!p.every(x=>typeof x==="string"&&/^[a-f0-9]{64}$/.test(x))||seen.has(p[0]))throw new Error("Повторное или некорректное фото");
   seen.add(p[0]);tags.push(["pm-photo",...p]);
  }
 }
 tags.push(["title",title],["location",city],["price",price,"RUB"],["status","active"]);
 const draft={kind:30402,created_at:Math.max(Math.floor(Date.now()/1000),previous?previous.created_at+1:0),tags,content:description};
 const signed=await n.signEvent(draft);
 if(previous)await api("/api/edit",{csrf:session.csrf,base:previous.id,event:JSON.stringify(signed)});
 else await api("/api/publish",{csrf:session.csrf,event:JSON.stringify(signed)});
 if(files.length)await api("/api/photo/reset",{csrf:session.csrf}).catch(()=>{});
 resetForm();await refresh();status(previous?"Подписанные изменения приняты":"Тестовое объявление подписано и принято");
});});
refresh();
