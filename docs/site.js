{
const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
const calme = matchMedia('(prefers-reduced-motion:reduce)').matches;

// Grandes lettres : une par une, pour la chute en escalier.
$('.chute h2 span').innerHTML = 'LOBA PARLE'.split(' ').map(m => `<span class="mot">${[...m].map(l => `<b>${l}</b>`).join('')}</span>`).join(' ');
$('.ondes').innerHTML = [35, 70, 48, 100, 62, 88, 40, 76, 30].map((h, n) => `<i style="--h:${h};--n:${n}"></i>`).join('');

// Animation liée au défilement.
const chute = $('.chute'), lettres = $$('.chute b'), bulles = $$('.vol i').map(e => ({ e, r: +e.style.getPropertyValue('--r'), v: +e.style.getPropertyValue('--v') }));
const suivantes = $$('.trio figure+figure');
let prevu = false;
const dessine = () => {
  prevu = false;
  const H = innerHeight, r = chute.getBoundingClientRect();
  if (r.top < H && r.bottom > 0) {
    // 0 quand la section entre dans l'écran, 1 quand elle en sort.
    const p = (H - r.top) / (r.height + H);
    lettres.forEach((b, i) => {
      const t = Math.min(1, Math.max(0, (p - .1 - i * .03) / .24)), reste = (1 - t) ** 3;
      b.style.transform = `translateY(${reste * H * .95}px) rotate(${reste * (i % 2 ? 9 : -7)}deg)`;
    });
    bulles.forEach(({ e, r, v }) => {
      e.style.transform = `translateY(${(.6 - p) * H * 2.3 * v}px) rotate(${r + (p - .6) * 30}deg)`;
    });
  }
  if (innerWidth > 820) suivantes.forEach((f, i) => {
    const q = f.parentNode.getBoundingClientRect();
    if (q.top < H && q.bottom > 0) f.style.transform = `translateY(${Math.max(0, q.top / H) * (i % 2 ? 110 : 60)}px)`;
  }); else suivantes.forEach(f => f.style.transform = '');
};
if (!calme) {
  const demande = () => { if (!prevu) { prevu = true; requestAnimationFrame(dessine); } };
  addEventListener('scroll', demande, { passive: true });
  addEventListener('resize', demande);
  dessine();
  if (matchMedia('(pointer:fine)').matches) {
    const point = $('.point');
    addEventListener('pointermove', e => { point.style.opacity = .55; point.style.transform = `translate(${e.clientX + 16}px,${e.clientY + 16}px)`; }, { passive: true });
  }
}

// Sous-titre : les mots changent de couleur quand la voix les lit.
if (!calme) {
  const lignes = ['Vos sous-titres, lus à voix haute.', 'Une voix pour chaque personnage.', 'Vos animés, en français.'], zone = $('#soustitre span');
  let ligne = 0, mot = 0;
  const pose = () => { zone.innerHTML = lignes[ligne].split(' ').map(m => `<span>${m}</span>`).join(' '); mot = 0; };
  pose();
  setInterval(() => {
    const mots = $$('span', zone);
    if (mot < mots.length) mots[mot].className = 'lu';
    else if (mot > mots.length + 2) { ligne = (ligne + 1) % lignes.length; pose(); return; }
    mot++;
  }, 380);
}

// Partie affichée dans le menu du bas.
const liens = $$('.bas a');
const vue = new IntersectionObserver(l => l.forEach(x => { if (x.isIntersecting) liens.forEach(a => a.classList.toggle('ici', a.hash === '#' + x.target.id)); }), { rootMargin: '-45% 0px -50% 0px' });
liens.forEach(a => vue.observe($(a.hash)));

// Film du haut : il tourne seulement quand on le voit.
const fond = $('#fond-film');
const surFilm = new IntersectionObserver(([x]) => x.isIntersecting ? fond.play().catch(() => {}) : fond.pause());
if (!calme) surFilm.observe(fond);


$('#copier').addEventListener('click', async e => {
  const b = e.currentTarget;
  try { await navigator.clipboard.writeText($('#cmd').textContent); b.textContent = 'Copié'; }
  catch { getSelection().selectAllChildren($('#cmd')); b.textContent = 'Sélectionné'; }
  setTimeout(() => b.textContent = 'Copier', 1800);
});

// Les boutons ont un lien direct dans la page. S'il existe une version plus récente, ils prennent ses fichiers.
const fichiers = { windows: /_windows\.exe$/, deb: /_amd64\.deb$/, alpine: /(_alpine|-r\d+)\.apk$/, android: /_android\.apk$/ };
// Sur Windows et Android, le bouton du haut télécharge directement l'application.
const systeme = /Android/.test(navigator.userAgent) ? 'Android' : /Windows NT/.test(navigator.userAgent) ? 'Windows' : '';
const boutonHaut = () => {
  if (!systeme) return;
  $('#direct').href = $(`[data-fichier=${systeme.toLowerCase()}]`).href;
  $('#direct').textContent = `Télécharger pour ${systeme}`;
};
boutonHaut();
fetch('https://api.github.com/repos/like2300/loba-app/releases/latest').then(r => r.ok ? r.json() : null).then(v => {
  if (!v) return;
  const nom = v.tag_name.replace(/^v/, '');
  $('#version').textContent = `Version ${nom}. Gratuit, pour un usage personnel. Il faut aussi une clé d’IA.`;
  $$('[data-fichier]').forEach(a => {
    const type = a.dataset.fichier, f = v.assets.find(x => fichiers[type].test(x.name));
    if (!f) return;
    a.href = f.browser_download_url;
    if (type === 'deb') {
      $('#cmd').textContent = `sudo apt install ./${f.name}`;
      if (f.digest?.startsWith('sha256:')) { $('#somme').textContent = f.digest.slice(7); $('#somme-version').textContent = nom; }
    }
    if (type === 'alpine') $('#cmd-alpine').textContent = `sudo apk add --allow-untrusted ./${f.name}`;
  });
  boutonHaut();
}).catch(() => {});

// Vidéos : rien n'est chargé de YouTube avant le clic. Sans JavaScript, le lien ouvre YouTube.
document.querySelectorAll('.youtube').forEach(lien => lien.addEventListener('click', e => {
  if (e.ctrlKey || e.metaKey || e.shiftKey) return;
  e.preventDefault();
  const boite = document.createElement('div'), film = document.createElement('iframe');
  boite.className = 'youtube';
  film.src = `https://www.youtube-nocookie.com/embed/${lien.dataset.yt}?autoplay=1&rel=0&hl=fr`;
  film.title = lien.getAttribute('aria-label').replace('Lire la vidéo : ', '');
  film.allow = 'autoplay; encrypted-media; picture-in-picture; fullscreen';
  film.allowFullscreen = true;
  film.referrerPolicy = 'strict-origin-when-cross-origin'; // YouTube refuse la lecture sans l'adresse du site.
  boite.append(film);
  lien.replaceWith(boite);
  film.focus();
}));

// Google Analytics : rien n'est chargé avant l'accord du visiteur.
const mesure = $('meta[name=mesure]').content, accord = $('#accord');
if (mesure) {
  const lire = () => { try { return localStorage.getItem('mesure'); } catch { return null; } };
  const lance = () => {
    window.dataLayer = window.dataLayer || [];
    window.gtag = function () { dataLayer.push(arguments); };
    gtag('js', new Date());
    gtag('config', mesure);
    document.head.append(Object.assign(document.createElement('script'), { async: true, src: `https://www.googletagmanager.com/gtag/js?id=${mesure}` }));
  };
  $('#info-mesure').innerHTML = 'Google Analytics compte les visites, seulement avec votre accord. <button type="button" id="choix">Changer mon choix</button>';
  $('#choix').addEventListener('click', () => { accord.hidden = false; $('button', accord).focus(); });
  $$('[data-accord]').forEach(b => b.addEventListener('click', () => {
    const avant = lire(), choix = b.dataset.accord;
    try { localStorage.setItem('mesure', choix); } catch {}
    accord.hidden = true;
    if (choix === 'oui' && avant !== 'oui') lance();
    if (choix === 'non' && avant === 'oui') {
      document.cookie.split('; ').map(c => c.split('=')[0]).filter(n => n.startsWith('_ga')).forEach(n => {
        document.cookie = `${n}=;max-age=0;path=/`;
        document.cookie = `${n}=;max-age=0;path=/;domain=${location.hostname}`;
      });
      location.reload();
    }
  }));
  if (lire() === 'oui') lance();
  else if (lire() !== 'non') accord.hidden = false;
  // Analytics ne reconnaît pas les fichiers .deb et .apk : le site compte lui-même ces téléchargements.
  addEventListener('click', e => {
    const a = e.target.closest('a[href*="/loba_"]');
    if (a && window.gtag) gtag('event', 'telechargement', { fichier: a.href.split('/').pop() });
  });
}
}
