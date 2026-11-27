# Cible PC modeste (branche `pascal-hdd-i3`)

Objectif : la version Xbox Series 1.0.2.1 de GTA VI dans le monde à environ 25 i/s, en rastérisation (sans lancer
de rayons), sur

| Pièce | Machine | Ce que cela veut dire ici |
| --- | --- | --- |
| Processeur | Core i3-8100 : 4 cœurs, 4 threads, 3,6 GHz, sans turbo | la console a 8 cœurs Zen 2 / 16 threads (environ 7 pour le titre) ; pas de `clzero`, `clwb`, `rdpid`, `rdpru`, SSE4a, SHA |
| Carte graphique | GeForce GTX 1070 8 Go (Pascal) | pas de mesh shaders (D3D12 tier none, pas de `VK_EXT_mesh_shader`), vagues de 32 voies |
| Mémoire | 16 Go | la couche et le titre prennent 20 à 25 Go sur les machines mesurées |
| Stockage | disques durs 5 400-7 200 tr/min (btrfs) ; le seul SSD porte les systèmes | la console lit en NVMe à 2,4 Go/s |
| Système | CachyOS (Linux) et Windows 11 sur le SSD (13 Go libres) | sous Linux, VIctory passe par Proton/vkd3d-proton |

Attente honnête : le travail processeur du titre seul a été mesuré à 30 i/s stables sans rien dessiner sur un
processeur de bureau à 8 cœurs. Sur 4 threads sans SMT, ce travail seul tombe probablement sous 25 i/s dans le
monde, avant les threads de la couche. Tout ce qui suit réduit la part de la couche ; la mesure du premier jour dira
si le titre tient.

## Fait sur cette branche

| Changement | Où | Preuve |
| --- | --- | --- |
| Mode disque pour DirectStorage : démarrage dans l'ordre du disque (C-SCAN) sur 1 024 lectures en attente par file, au plus 2 lectures de fichier à la fois, décompression zlib/BCPack sur tous les workers ; `VICTORY_DSTORAGE_HDD=1` ou détection Windows de la pénalité de recherche | `third_party/victory/crates/victory-hle/src/modules/dstorage.rs` | 7 tests unitaires ; modèle Python sur le disque 5 400 tr/min de cette machine : 10,1 → 20,2 Mo/s en lectures aléatoires de 48 à 512 Kio (mesuré) |
| Pools de workers 3/2/2 sous 8 processeurs logiques (au lieu de 8/6/4) ; les workers de pipelines restent à 3 (avec 1, le monde est resté noir de longues minutes sur un i3-8100 : environ 2 100 à 2 450 dessins par image écartés « being made ») | `crates/anyxboxx/src/run/settings.rs` | tests unitaires ; workers de pipelines observés en jeu (journal VIctory), pools non mesurés |
| `anyxboxx run --console series-s` transmis à `victory run` | `crates/anyxboxx/src/run/` | test unitaire |
| Profil `linux-nvidia` (CLI `--profile linux-nvidia` et le lanceur) : les valeurs Proton de linux-amd pour une carte de 8 Go et `DXVK_CONFIG=dxgi.hideNvidiaGpu = False` ; profils et surcharges acceptent les noms `DXVK_` | `crates/anyxboxx/src/run/settings.rs`, `crates/anyxboxx-launcher/profiles.toml` | tests unitaires ; pas mesuré dans le jeu |
| Formes immédiates `extrq`/`insertq` SSE4a et `rdpid r8..r15` remplacées à leur première faute par un saut vers un stub qui fait la même chose avec des instructions Intel (`VICTORY_PATCH_SSE4A=0`, `VICTORY_PATCH_RDPID=0` pour émuler à chaque fois) | `third_party/victory/crates/victory-loader/src/console_stubs.rs` | stubs exécutés sur le processeur contre la référence sur 6 000 champs aléatoires chacun, tous les registres et drapeaux vérifiés ; un test du patch à la première faute |
| `rdpru` remplacé par `rdtsc; nop` à sa première faute (`VICTORY_PATCH_RDPRU=0` pour émuler à chaque fois) | `third_party/victory/crates/victory-loader/src/console_insn.rs` | test qui exécute le code patché |
| Décodeur des instructions console réécrit d'après les encodages Intel et AMD (copie GPL-2.0 de XCL retirée) ; corrige une boucle `clzero` reconnue sur un `cmp` sans rax, et les boucles derrière un préfixe de segment | `third_party/victory/crates/victory-loader/src/console_decode.rs` | 10 tests unitaires ; mêmes réponses que l'ancien décodeur sur 3 millions d'entrées générées, hors ces deux corrections |
| Mémoire du titre sans copie sous Wine/vkd3d-proton, sur demande : les vues du pool de pages ouvertes en place à travers une vue à nous (`VICTORY_INPLACE_VIEWS=1`, avec `VICTORY_INPLACE=1` ou `2`) ; désactivé dans tous les profils | `third_party/victory/crates/victory-gpu/src/inplace/wine.rs`, `inplace.rs` ; `LINUX_NVIDIA_ZERO_COPY` dans `crates/anyxboxx/src/run/settings.rs` | tests unitaires (verdict, lignes de découpe) et tests WARP (écrits, pas encore compilés) ; pas mesuré dans le jeu |

## Réglages à essayer le premier jour (Windows d'abord)

Windows évite les coûts de Wine sur les exceptions, la surveillance d'écriture et le wineserver : sous Linux, la
RX 9070 XT mesurée faisait 3,7 i/s là où les machines Windows de même classe dépassent 20. Les disques durs sont en
btrfs : Windows a besoin de [WinBtrfs](https://github.com/maharmstone/btrfs) ou d'une partition NTFS pour lire le
paquet.

```powershell
anyxboxx run --game-dir <votre paquet> --console series-s `
  --override VICTORY_OUTPUT=1280x720 `
  --override VICTORY_DSTORAGE_HDD=1 `
  --override VICTORY_PORT_CONSTANTS=1
```

- `--console series-s` : le chemin Series S du titre (cibles de rendu plus petites, 7 776 Mio de mémoire titre au
  lieu de 13,5 Gio).
- `VICTORY_OUTPUT=1280x720` : le plus petit mode de sortie du titre ; son upscaler rend alors aux 2/3 (environ
  853x480).
- `VICTORY_PORT_CONSTANTS=1` : le tas de constantes de 185 Mo du titre ouvert en place (plus d'envoi de 17 Mo par
  image, plus des ~6 000 remplissages de constantes par image côté processeur). Désactivé par défaut en amont :
  vérifier le journal et l'image.
- Les dessins par mesh shader (dont la végétation) passent par le repli mesh sur Pascal (`VICTORY_MESH_FALLBACK`,
  actif par défaut quand l'hôte n'a pas de mesh shaders ; `0` les abandonne comme avant, comptés dans `DROPPED`).
  Chaque programme mesh tourne aussi comme compute shader qui écrit ses sommets et primitives dans un tampon par
  liste, dessiné par un vertex shader de passage avec le pixel shader et l'état du titre. Les exécutions mesh
  indirectes lisent leurs nombres de groupes sur le GPU : une petite passe change les enregistrements bornés en un
  dispatch indirect (le plus grand nombre) et un dessin indirect par enregistrement. Le tampon est plafonné par
  `VICTORY_MESH_FALLBACK_MB` (64 Mio par défaut, par liste de commandes) : les groupes d'un dispatch au-delà de ce
  qui tient sont coupés, et une exécution indirecte prend toujours un tampon de la taille du plafond. Testé sur la
  GTX 1070 avec des programmes de test seulement, pas encore dans le jeu. `DispatchMeshX` avec arguments indirects
  reste abandonné, comme sur les cartes à mesh shaders.

## La GTX 1070 sous vkd3d-proton (mesuré)

vkd3d-proton 3.2 (Proton Experimental), NVIDIA 580.196.7, une sonde à nous : shader model 6.6, resource binding
tier 3, opérations de vague à 32 voies, atomiques 64 bits sur ressources typées et du tas de descripteurs,
`OpenExistingHeapFromAddress` (il a ouvert 1 Mio de notre mémoire), DXR tier 1.0 (trop lent sur Pascal) ; pas de
mesh shaders, pas d'opérations 16 bits natives (le traducteur n'en demande jamais). Par défaut, le `dxgi.dll` de
DXVK présente la carte comme une AMD (vendor 0x1002, device 0x73df) : le profil `linux-nvidia` l'en empêche.

Les tests de shaders de VIctory sur la carte (`victory-shader` lib, Wine, `--test-threads=1`) : 315 réussis,
1 échoué : `stub_pipeline_is_created` attend que le runtime refuse un conteneur DXIL au condensé faux, ce que
vkd3d-proton ne vérifie pas. Les tests mesh sont sautés (pas de mesh shaders).

## La mémoire à 16 Go (lu dans le code, pas mesuré)

- Le mode « hôte limité » de VIctory est déjà actif sur tout PC de 32 Go ou moins (`residency::limited_host_ram`) :
  les 20-25 Go mesurés l'étaient avec lui.
- La mémoire du titre est engagée au mappage et résidente au premier accès (`xmem.rs`) ; le modèle de console ne la
  plafonne pas (`--console series-s` ne change que ce que le titre demande). Il faut un grand fichier d'échange.
- Les plus grosses parts de la couche : copies hôte des tampons du titre (aucun plafond côté processeur ;
  `VICTORY_PORT_CONSTANTS=1` retire la copie du tas de constantes de 185 Mo), fenêtres de mémoire du titre (3,3 à
  3,6 Go dans les runs cités ; plafonnées seulement par `VICTORY_WINDOW_BUDGET_MB`, non défini par défaut, et
  seulement sous pression mémoire), instantanés (pool borné à 512 Mio), staging des textures (2,1 Go en fin d'un
  ancien run), la bibliothèque de pipelines mappée (1,3 à 1,5 Go, adossée au fichier, libérée au repos).
- Sur une carte de 8 Go, le débordement de VRAM part en mémoire système (6 Go de mémoire partagée vus sur une
  RTX 5060 8 Go) : le profil `linux-nvidia` reprend les valeurs 8 Go mesurées du lanceur
  (`VICTORY_CARD_BUFFERS_MB=512`, `VICTORY_TEXTURE_ROOM_PERCENT=85`).
- À essayer le premier jour (non mesuré) : `VICTORY_WINDOW_BUDGET_MB=1536`, `VICTORY_SNAPSHOT_POOL=64`,
  `VICTORY_DSTORAGE_STAGING_MB=128`. `VICTORY_LIST_POOL_MB`, `VICTORY_STAGING_POOL_MB`, `VICTORY_VRAM_IDLE_MS` et
  `VICTORY_TEXTURE_MAX_SIZE`, cités par d'anciens docs et préréglages, ne sont pas lus par ce code.

## Mémoire du titre sans copie sous Linux (écrit, pas mesuré)

VIctory garde une copie hôte (un « miroir ») de chaque tampon du titre et de chaque fenêtre de mémoire du titre
qu'un shader utilise, cherche ce que le titre y a écrit, l'envoie et rapatrie ce que les shaders ont écrit : du
travail processeur sur les 4 cœurs et de la RAM à côté de la mémoire du titre (environ 22 Go privés sur les essais
Windows, mémoire du titre et miroirs). En place, le GPU lit et écrit directement les octets du titre.

Pourquoi `VICTORY_INPLACE=1` n'a placé qu'une fenêtre de 2 Mo sous Windows : il ne prend que la mémoire privée
(celle de `XMemVirtualAlloc`, engagée en entier). La mémoire de vues, le pool de pages où le titre projette ses pages
physiques, était refusée : Windows refuse comme tas sa section `SEC_RESERVE`, et un tas ouvert sur la vue du titre
l'empêcherait d'y projeter d'autres pages (erreur 87).

Ce qui change sous Wine et vkd3d-proton (lu dans le source de vkd3d-proton, `libs/vkd3d/device.c` et `memory.c` ;
pas mesuré dans le jeu) :

- `xmem` crée la section du pool de pages en `SEC_COMMIT` sous Wine (un fichier creux, gratuit tant qu'il n'est
  pas touché).
- `OpenExistingHeapFromAddress1` ne vérifie rien de l'adresse : il importe `[adresse, adresse + taille)` par
  `VK_EXT_external_memory_host` (le pilote de la GTX 1070 annonce 4 Kio pour `minImportedHostPointerAlignment`).
  `OpenExistingHeapFromAddress` garde la règle de Windows (la base d'une allocation entière, une seule
  protection) ; `OpenExistingHeapFromFileMapping` projette toute la section, l'importe puis la retire : jamais
  utilisé ici.
- Quand l'import échoue, vkd3d-proton n'échoue pas : il rend un tas de sa propre mémoire, et le GPU travaille
  alors sur d'autres octets que ceux du titre. Rien dans le résultat de l'appel ne le montre.
- Wine ignore tout de l'import : `VirtualFree`/`VirtualProtect` n'échouent jamais avec l'erreur 87. Si le titre
  mettait une autre page dans sa vue, le GPU garderait l'ancienne, sans que rien ne le voie.

Ce que fait `VICTORY_INPLACE_VIEWS=1` (sous Wine seulement ; ignoré avec un avertissement ailleurs) :

- Chaque section reçoit une vue à nous de toute la section (déjà faite pour le code d'atterrissage,
  `inplace::beside`), et des tronçons de cette vue alignés sur 4 Mio autour de ce qui est demandé sont ouverts
  comme tas (des régions). Une région désigne des pages de la section, pas des adresses du titre : elle reste
  juste quoi que le titre projette où. Jamais les vues du titre lui-même.
- Un tampon ou une fenêtre du titre dont les pages de 64 Kio forment une seule suite d'une section (des vues qui
  se suivent en mémoire et dans la section) devient un tampon placé dans une région : rien n'est copié, suivi,
  envoyé ni rapatrié pour lui. Les pages éparses restent des copies.
- Quand le titre projette ou retire des pages à une telle adresse, ce qui y est placé est lâché avant le
  changement (`title_memory_freeing`, comme tout ce qui est en place) ; l'usage suivant le replace ou fait une copie.
- Avant la première région, un auto-test sur une mémoire à lui (une section engagée, deux vues, une partie de
  l'une ouverte) vérifie que le GPU lit ce que le processeur a écrit par l'autre vue et que ses écritures y
  apparaissent ; sinon le réglage ne fait rien pour la partie. Chaque nouvelle région est ensuite lue une fois par
  le GPU (64 Kio) et comparée à ce que lit le processeur ; une majorité d'octets différents coupe le réglage pour
  le reste de la partie.
- `VICTORY_INPLACE_VIEWS_MB` (2048) : le total maximal des régions. Une région est gardée jusqu'à ce que sa section
  disparaisse (rien ne dit quand son dernier tampon lâche le tas), et notre vue d'une section qui a eu des régions
  reste projetée après sa disparition.
- `VICTORY_INPLACE_PROBE=1` lance aussi l'auto-test au démarrage et le journalise.

Pour l'essayer avec le profil `linux-nvidia` (le profil ne l'applique pas ; l'ensemble est
`LINUX_NVIDIA_ZERO_COPY` dans `crates/anyxboxx/src/run/settings.rs`) :

```sh
anyxboxx run --profile linux-nvidia --game-dir <votre paquet> \
  --override VICTORY_INPLACE=2 --override VICTORY_INPLACE_VIEWS=1 --override VICTORY_INPLACE_PROBE=1
```

`VICTORY_INPLACE=1` se limite aux fenêtres hors tampons ; `2` y ajoute les tampons du titre (pas les gros, gardés
dans la mémoire de la carte) et ne doit pas rencontrer `VICTORY_LATE_WAIT=1` (le profil met `0`).

Risques (aucun mesuré) :

- Le pilote épingle chaque page d'une région : les pages du fichier creux jamais touchées deviennent de la RAM,
  jusqu'à 4 Mio de marge autour de chaque demande, et des pages épinglées ne peuvent pas aller dans le swap.
- Le GPU lit ces tampons par le PCIe 3.0 au lieu de sa propre mémoire : les images peuvent ralentir même là où le
  processeur est soulagé.
- La mémoire privée de `VICTORY_INPLACE` 1/2 est ouverte aux adresses du titre lui-même : sous Wine le titre peut
  libérer ces pages pendant que le tas existe (pas d'erreur 87) ; le runtime lâche d'abord par son crochet de
  `VirtualFree`, mais un désengagement fait autrement laisserait le GPU sur les anciennes pages. Wine implémente
  aussi les write watches par protection de page : on ne sait pas si le pilote NVIDIA importe ces pages en lecture
  seule (le contrôle par région ne détecte un repli silencieux que là où les octets ne sont pas nuls).
- Entre la recherche de ce que montre une adresse du titre et l'usage du tampon, le titre peut y projeter
  d'autres pages ; la même fenêtre existe dans le chemin en place de Windows et dans le port de rendu 1.
- Les écritures du GPU par un tampon placé ne sont pas vues par les gardes des autres copies des mêmes pages (comme
  pour le port de rendu 1).

À mesurer : les lignes de l'auto-test (`in place views self-test:`), puis toutes les dix secondes les deux lignes
`title memory in place` / `view memory in place` (régions, Mo épinglés, tampons placés, raisons des refus, verdicts
du contrôle) ; face à une partie sans ces réglages : octets privés et working set du processus, temps processeur
par thread de nos workers, temps d'image, et l'image (une géométrie fausse ou un scintillement signifient une
mémoire périmée ou autre).

## À mesurer d'abord (build diagnostics)

1. Exceptions des instructions propres à la console : la ligne `a console CPU instruction this CPU lacks` et les
   comptes par site. Patchés après la première faute : `clwb`, `monitorx`/`mwaitx`, les boucles `clzero`, et sur
   cette branche `rdpru`, les formes immédiates SSE4a et `rdpid r8..r15`. Encore émulés à chaque passage : `clzero`
   seul, les formes registre SSE4a et `rdpid` de rax..rdi (4 octets : trop courts pour un saut).
2. Les lignes de débogage `dstorage: last 5.0 s` : `mb_per_s`, `reading_workers`, `waiting`, avec et sans
   `VICTORY_DSTORAGE_HDD=1`.
3. Le processeur par thread (`VICTORY_PROFILE=<de>,<à>,<ms>,<fichier>`) : les threads du titre contre les nôtres.
4. Ensemble de travail et défauts de page : à 16 Go, la pagination vers le disque coûterait plus que tout le reste.

## Ensuite, dans l'ordre

1. Si l'étape 1 ci-dessus montre les formes de 4 octets chaudes : les patcher en déplaçant l'instruction suivante
   dans le stub (il faut un décodeur de longueurs et aucune cible de saut dans les octets déplacés).
2. Licence réglée : XCL est GPL-3.0-or-later depuis son commit 06f90c1 (2026-11-27, pull request #3002), donc
   `emulate` dans `victory-loader/src/console_insn.rs` (porté de `eh.rs` de XCL) peut rester. Le décodeur est de
   toute façon `console_decode.rs`, écrit d'après les encodages publics. Le code de XCL peut désormais être
   porté : sa mémoire unifiée sans copie (`crates/xcl/src/gpu/uma.rs`), son décodeur XMA2 et son émetteur DXIL
   direct.
3. Mesh shaders sur Pascal : le repli ci-dessus est en place ; le mesurer dans le jeu (nombres de dessins, temps
   d'image, coupes du plafond dans le journal) et comparer son image à celle d'une carte à mesh shaders.
4. Mémoire : plafonner les caches de shaders/pipelines et les tampons carte de la couche pour 16 Go.
