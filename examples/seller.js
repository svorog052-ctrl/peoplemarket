document.querySelectorAll("form.listing-form").forEach(form => {
  form.addEventListener("submit", async event => {
    event.preventDefault();
    const button = form.querySelector("button[type=submit]");
    const status = form.querySelector("[role=status]");
    button.disabled = true;
    try {
      const file = form.querySelector("input[type=file]").files[0];
      const data = new FormData(form);
      data.delete("picture");
      const body = new URLSearchParams(data);
      if (file) {
        if (file.size > 1048576) throw new Error("Фото должно быть не больше 1 МБ.");
        const encoded = await new Promise((resolve,reject) => {
          const reader = new FileReader();
          reader.onerror = reject;
          reader.onload = () => resolve(String(reader.result).split(",")[1]);
          reader.readAsDataURL(file);
        });
        body.set("photo", encoded);
      }
      const result = await fetch(form.action, {method:"POST", body, credentials:"same-origin", redirect:"follow"});
      if (!result.ok) throw new Error(await result.text());
      location.assign("/seller");
    } catch (error) {
      status.textContent = error.message || "Не удалось сохранить объявление.";
      button.disabled = false;
    }
  });
});