"use strict";
const el=id=>document.getElementById(id);
let session=null;
let busy=false;
function status(s){el("status").textContent=s;}
async function api(path,data){
 const response=await fetch(path,{method:data===undefined?"GET":"POST",credentials:"same-origin",cache:"no-store",headers:data===undefined?{}:{"Content-Type":"application/json"},body:data===undefined?undefined:JSON.stringify(data)});
 if(!response.ok)throw new Error("HTTP "+response.status);
 return response.json();
}
function render(s){
 session=s;el("desk").hidden=!s;el("logout").hidden=!s;el("login").hidden=!!s;
 el("author").textContent=s?s.author:"";
 el("list").replaceChildren();
 if(s)for(const raw of s.listings){
  const event=JSON.parse(raw);
  const title=event.tags.find(t=>t[0]==="title")?.[1]||"Без названия";
  const article=document.createElement("article");
  const heading=document.createElement("strong");heading.textContent=title;
  const desc=document.createElement("p");desc.textContent=event.content;
  article.append(heading,desc);el("list").append(article);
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
el("publish").addEventListener("submit",e=>{e.preventDefault();action(async()=>{
 if(!session)return;
 const n=signer();if(await n.getPublicKey()!==session.author)throw new Error("Выберите тот же ключ");
 const title=el("title").value.trim(),city=el("city").value.trim(),price=el("price").value,description=el("description").value;
 if(!title||!city||!/^\d{1,12}$/.test(price))throw new Error("Проверьте поля");
 const draft={kind:30402,created_at:Math.floor(Date.now()/1000),tags:[["d",crypto.randomUUID()],["title",title],["location",city],["price",price,"RUB"],["status","active"]],content:description};
 const signed=await n.signEvent(draft);
 await api("/api/publish",{csrf:session.csrf,event:JSON.stringify(signed)});
 await refresh();status("Тестовое объявление подписано и принято");el("publish").reset();
});});
refresh();
