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

// Démo : on change de son sans perdre l'instant de la scène.
const film = $('#film'), sons = $$('[data-film]');
sons.forEach(b => b.addEventListener('click', () => {
  if (b.getAttribute('aria-pressed') === 'true') return;
  const t = film.currentTime;
  sons.forEach(x => x.setAttribute('aria-pressed', x === b));
  film.src = b.dataset.film;
  film.addEventListener('loadedmetadata', () => { film.currentTime = t; film.play().catch(() => {}); }, { once: true });
}));

$('#copier').addEventListener('click', async e => {
  const b = e.currentTarget;
  try { await navigator.clipboard.writeText($('#cmd').textContent); b.textContent = 'Copié'; }
  catch { getSelection().selectAllChildren($('#cmd')); b.textContent = 'Sélectionné'; }
  setTimeout(() => b.textContent = 'Copier', 1800);
});

// Dernière version publiée. Sans réponse de GitHub, le bouton ouvre la page des versions.
fetch('https://api.github.com/repos/like2300/loba-app/releases/latest').then(r => r.ok ? r.json() : null).then(v => {
  if (!v) return;
  const nom = v.tag_name.replace(/^v/, '');
  $('#version').textContent = `Version ${nom}. Gratuit, pour un usage personnel. Il faut aussi une clé d’IA.`;
  $$('[data-fichier]').forEach(a => {
    const f = v.assets.find(x => x.name.endsWith(a.dataset.fichier));
    if (!f) return;
    a.href = f.browser_download_url;
    if ('attente' in a.dataset) { a.removeAttribute('aria-disabled'); a.textContent = 'Télécharger le .apk'; }
    if (f.name.endsWith('.deb')) $('#cmd').textContent = `sudo apt install ./${f.name}`;
  });
}).catch(() => {});
}
