document.querySelectorAll("form.listing-form").forEach(form => {
  const input=form.querySelector("input[type=file]");
  const status=form.querySelector("[role=status]");
  input.addEventListener("change",()=>{const files=Array.from(input.files);status.textContent=files.length ? "Выбрано фото: "+files.length : "";});
  form.addEventListener("submit", async event => {
    event.preventDefault();
    const button=form.querySelector("button[type=submit]");
    button.disabled=true;
    try {
      const files=Array.from(input.files);
      if(files.length>8) throw new Error("Можно выбрать до восьми фото.");
      if(files.some(f=>f.size>1048576)||files.reduce((n,f)=>n+f.size,0)>4194304) throw new Error("До 1 МБ на фото и 4 МБ на всю галерею.");
      const data=new FormData(form);data.delete("picture");
      const body=new URLSearchParams(data);
      const encoded=[];
      for(const file of files) encoded.push(await new Promise((resolve,reject)=>{
        const reader=new FileReader();reader.onerror=()=>reject(new Error("Не удалось прочитать фото."));reader.onload=()=>resolve(String(reader.result).split(",")[1]);reader.readAsDataURL(file);
      }));
      if(encoded.length) body.set("photo",encoded.join(","));
      const result=await fetch(form.action,{method:"POST",body,credentials:"same-origin",redirect:"follow"});
      if(!result.ok) throw new Error(await result.text());
      location.assign("/seller");
    } catch(error) {
      status.textContent=error.message||"Не удалось сохранить объявление.";
      button.disabled=false;
    }
  });
});