<!--
source: seven X threads about celld, second sweep after the launch-day capture
      (raw/2026-08-05-x-celld-launch-replies.md, -quotes.md):
      - https://x.com/rough__sea/status/2087251064211050541  "new celld release
        before the week is out" (2026-08-11, 245 likes)
      - https://x.com/rough__sea/status/2086238622395855232  "durable objects is
        possibly the worst named best product ever" (2026-08-08, 1,261 likes)
      - https://x.com/rough__sea/status/2085059791538532857  "holy grail of
        application platforms - the only database you need is S3" (1,120 likes)
      - https://x.com/jpschroeder/status/2085099179110703584  agents essay
        (1,404 likes)
      - https://x.com/flaviocopes/status/2085804730668699951  architecture
        write-up announcement (838 likes)
      - https://x.com/farhanhelmycode/status/2085742226110357927  local
        multi-agent build (388 likes)
      - https://x.com/sethgho/status/2085219503252615670  homelab migration
        report (18 likes)
fetched: 2026-08-12 (twitterapi.io /twitter/tweet/replies/v2 and
      /twitter/tweet/quotes, paginated to exhaustion per thread. Text verbatim,
      t.co links unresolved, wrapped at 80 columns. Tweets already present in
      the 2026-08-05 captures are deduplicated out; each thread lists replies
      first, then quote tweets, roughly newest first.)
why kept: the week-one reception beyond the announcement thread. Notable:
      advait3000's split-brain-side-effects claim (CAS gates state, not
      egress) independently restating the EC problem in
      raw/2026-08-06-heyang-external-consistency-proposal.md; rusabuilds on
      first-request cold-start paying the full S3 download; dok2001 (Dane
      Knecht, Cloudflare) revealing DOs were originally named "Durable
      Agents"; Ryan confirming 0.2.0 is imminent and "not going to claim the
      system is without bugs"; Coolify announcing a one-click template;
      recurring unanswered asks: R2 as backing store, Workers KV API, Deno
      Deploy integration, shared-isolate security.
-->

# X follow-up threads: celld week-one reception (2026-08-05 .. 2026-08-12)

## Thread: @rough__sea — 245 likes, 12 replies, 1 quotes

https://x.com/rough__sea/status/2087251064211050541

> new celld release before the week is out https://t.co/ODhJq4QBIV

- [reply] **@sabbbbbir** (sab bir, 587 followers, 0 likes,
  Wed Aug 12 04:46:25,
  https://x.com/sabbbbbir/status/2087400289393639844):
  @rough__sea Absolutely amazing project

- [reply] **@JacobPetterle** (Jacob, 165 followers, 1 likes,
  Wed Aug 12 04:07:35,
  https://x.com/JacobPetterle/status/2087390514266173716):
  i'm super debating whether I want to run this or Cloudflare DOs.

  we're running edge GPU data centers @PerimeterCmpute and I LOVE @Cloudflare so
  much and will use them for everything else, but runnings these on prem on the
  GPU clusters would be literally insane.

  Thoughts? when would you use this over @Cloudflare's managed version? (ignore
  the cost tradeoff)

- [reply] **@rough__sea** (Ryan Dahl, 44799 followers, 1 likes,
  Wed Aug 12 04:11:20,
  https://x.com/rough__sea/status/2087391458580168857):
  @JacobPetterle @PerimeterCmpute @Cloudflare we're 0.1.0 soon to release 0.2.0
  - I'm not going to claim the system is without bugs. but agree onprem in GPU
  clusters sounds cool. webgpu?

- [reply] **@patrickgwsmith** (Patrick Smith, 1340 followers, 0 likes,
  Wed Aug 12 03:03:08,
  https://x.com/patrickgwsmith/status/2087374297484718403):
  @rough__sea Is the trade-off for cells sharing an isolate security?

- [reply] **@tangledcircuit** (Tangled Circuit, 429 followers, 0 likes,
  Wed Aug 12 02:36:53,
  https://x.com/tangledcircuit/status/2087367690578989483):
  @rough__sea Celld is amazing

- [reply] **@sharno3** (sharno3 🐌, 6349 followers, 0 likes,
  Wed Aug 12 01:10:35,
  https://x.com/sharno3/status/2087345970681905622):
  @rough__sea Is there a plan to have a version where the workers as Rust native
  statically linked code?

  Will complicate deployment but I think the speed and reliability will be
  insane 🚀

- [reply] **@peculiarnewbie** (peculiarnewbie, 98 followers, 0 likes,
  Tue Aug 11 23:39:54,
  https://x.com/peculiarnewbie/status/2087323151189573834):
  @rough__sea i feel like game devs would absolutely love this

- [reply] **@0xwthw** (wthw, 78 followers, 0 likes,
  Tue Aug 11 23:05:48,
  https://x.com/0xwthw/status/2087314569077088460):
  @rough__sea absolute bonkers

- [reply] **@WHellHaus** (Hellhaus, 67 followers, 0 likes,
  Tue Aug 11 21:36:10,
  https://x.com/WHellHaus/status/2087292012014014536):
  @rough__sea > 32 cells share each isolate
  Is this configurable? Seems like if you might have long running processes in a
  cell you'd actually want to optimize for separate threads

- [reply] **@_hashnbash** (Kev, 2 followers, 0 likes,
  Tue Aug 11 21:23:47,
  https://x.com/_hashnbash/status/2087288898204430718):
  @rough__sea Is it pronounced cell-dee or seld?
  Cc @stolinski

- [reply] **@brianmichel** (Brian Michel, 2850 followers, 0 likes,
  Tue Aug 11 20:44:32,
  https://x.com/brianmichel/status/2087279020115136863):
  @rough__sea HELL YEAH

- [reply] **@RaoTwts** (Rao Twts, 121 followers, 0 likes,
  Tue Aug 11 18:59:24,
  https://x.com/RaoTwts/status/2087252561766043936):
  @rough__sea I don’t see it yet

- [reply] **@ttraenkler** (Thomas Tränkler 🐇, 537 followers, 4 likes,
  Tue Aug 11 18:54:42,
  https://x.com/ttraenkler/status/2087251379941171677):
  @rough__sea Interested in integrating @js2wasm for even tighter packing?

- [reply] **@rough__sea** (Ryan Dahl, 44799 followers, 6 likes,
  Tue Aug 11 18:58:45,
  https://x.com/rough__sea/status/2087252395537608877):
  @ttraenkler @js2wasm might be worth an experiment eventually but still working
  out more basic things - that well isn't dry yet

- [reply] **@ttraenkler** (Thomas Tränkler 🐇, 537 followers, 0 likes,
  Tue Aug 11 18:59:24,
  https://x.com/ttraenkler/status/2087252559991869610):
  @rough__sea @js2wasm Cool, no rush. When would be a good time to try it out?

- [reply] **@ttraenkler** (Thomas Tränkler 🐇, 537 followers, 3 likes,
  Tue Aug 11 19:04:22,
  https://x.com/ttraenkler/status/2087253809609273624):
  @rough__sea @js2wasm Is this what I should look into for integration?
  https://t.co/4JhnbyY9Pv

- [reply] **@biwanczuk** (Bartek Iwańczuk, 1201 followers, 1 likes,
  Tue Aug 11 20:00:50,
  https://x.com/biwanczuk/status/2087268019974094971):
  @ttraenkler @rough__sea @js2wasm Yes, feel free to ping me in an issue or PR

- [reply] **@ttraenkler** (Thomas Tränkler 🐇, 537 followers, 0 likes,
  Tue Aug 11 20:04:02,
  https://x.com/ttraenkler/status/2087268828023504992):
  @biwanczuk @rough__sea @js2wasm Will do, thanks!

- [quote] **@liltechnomancer** (🍄 Daemonologist 😈, 125 followers, 0 likes,
  Tue Aug 11 23:58:07,
  https://x.com/liltechnomancer/status/2087327736939606120):
  Once again I ask. Would you like educational materials on building with DO's?


## Thread: @rough__sea — 1261 likes, 37 replies, 5 quotes

https://x.com/rough__sea/status/2086238622395855232

> "durable objects" is possibly the worst named best product ever

- [reply] **@emoporemilio** (🇺🇾 Emilio Franceschini, 73 followers, 0 likes,
  Tue Aug 11 19:44:44,
  https://x.com/emoporemilio/status/2087263968926503205):
  @rough__sea what would you have called it

- [reply] **@gregthompsonjr** (Greg, 325 followers, 0 likes,
  Mon Aug 10 04:06:37,
  https://x.com/gregthompsonjr/status/2086665496401711167):
  @rough__sea 😂

- [reply] **@untilhamza** (hamza!, 405 followers, 0 likes,
  Mon Aug 10 03:36:59,
  https://x.com/untilhamza/status/2086658040196141285):
  @rough__sea ahahaha , true!

- [reply] **@raymondjacobson** (ray j, 716 followers, 1 likes,
  Mon Aug 10 00:42:54,
  https://x.com/raymondjacobson/status/2086614231689126363):
  @rough__sea this is the story of cloudflare

- [reply] **@Nipsuli** (Nipsuli, 89 followers, 0 likes,
  Sun Aug 09 22:37:02,
  https://x.com/Nipsuli/status/2086582555961115008):
  @rough__sea 100% agree. It’s absolutely my favorite cloud primitive

- [reply] **@kaoscodes** (Antonio Pellegrino, 14 followers, 5 likes,
  Sun Aug 09 16:28:54,
  https://x.com/kaoscodes/status/2086489908747669739):
  @rough__sea hear me out https://t.co/aGQ5xwDgO2

- [reply] **@schrepfler** (schrepfler, 978 followers, 0 likes,
  Sun Aug 09 16:09:01,
  https://x.com/schrepfler/status/2086484905874100576):
  @rough__sea Wasn't the Akka terminology persisted actors?

- [reply] **@theodorbatel** (Theodor Batel, 157 followers, 0 likes,
  Sun Aug 09 13:36:48,
  https://x.com/theodorbatel/status/2086446600872775848):
  @rough__sea Coordinator would have been a better name.

- [reply] **@Yetee_** (Yeti -, 164 followers, 0 likes,
  Sun Aug 09 12:59:12,
  https://x.com/Yetee_/status/2086437136824213888):
  @rough__sea I don’t get what celld is? Is it not just cloudflare services?

- [reply] **@shyam_on_x** (SHYAM™, 189 followers, 0 likes,
  Sun Aug 09 11:23:32,
  https://x.com/shyam_on_x/status/2086413061317915109):
  @rough__sea I propose “Stateful Actors”

- [reply] **@devdavedotdev** (devdave, 291 followers, 0 likes,
  Sun Aug 09 11:11:24,
  https://x.com/devdavedotdev/status/2086410010016297302):
  @rough__sea i agree, and i’ve been using it so extensively

- [reply] **@otarch** (Otar Chekurishvili, 714 followers, 0 likes,
  Sun Aug 09 08:34:52,
  https://x.com/otarch/status/2086370614718198070):
  @rough__sea So is Postgresql

- [reply] **@adav** (Andrew Davidson, 387 followers, 0 likes,
  Sun Aug 09 08:04:18,
  https://x.com/adav/status/2086362924424028555):
  @rough__sea Should’ve been Durable Actors

- [reply] **@RohitPaulK** (Paul Kuruvilla, 2017 followers, 0 likes,
  Sun Aug 09 07:40:33,
  https://x.com/RohitPaulK/status/2086356947897610247):
  @rough__sea I think it’s a pretty great name - Alan Kay would approve

- [reply] **@__tosh** (Thomas Schranz 🍄, 9489 followers, 2 likes,
  Sun Aug 09 06:48:03,
  https://x.com/__tosh/status/2086343737102282928):
  @rough__sea duracell

- [reply] **@spikeysanju** (Sanju, 3291 followers, 0 likes,
  Sun Aug 09 06:37:13,
  https://x.com/spikeysanju/status/2086341006761558443):
  @rough__sea @grok suggest a few name ideas.

- [reply] **@tpozbl** (Sony AK, 265 followers, 0 likes,
  Sun Aug 09 06:12:13,
  https://x.com/tpozbl/status/2086334719453790295):
  @rough__sea makes everything else not durable

- [reply] **@Southclaws** (barney, 853 followers, 1 likes,
  Sun Aug 09 05:40:07,
  https://x.com/Southclaws/status/2086326638371897560):
  @rough__sea thought it was yet another s3 api for the longest time…

- [reply] **@grrowl** (me, an internetual, 450 followers, 0 likes,
  Sun Aug 09 03:03:11,
  https://x.com/grrowl/status/2086287144226824522):
  @rough__sea Nanoservices was a bit on the nose

- [reply] **@anthonycorletti** (Anthony Corletti, 653 followers, 2 likes,
  Sun Aug 09 02:59:47,
  https://x.com/anthonycorletti/status/2086286290740183432):
  @rough__sea Exactly. Dropped a 45 lb weight on my toe and it didn’t break.
  Durable object? Sounds right to me. Does what it says on the tin.

- [reply] **@arjunkmrm** (june, 1128 followers, 2 likes,
  Sun Aug 09 02:20:37,
  https://x.com/arjunkmrm/status/2086276433773772918):
  @rough__sea Stateful worker might’ve been better…

- [reply] **@GeorgeMayer** (George Mayer, 5481 followers, 0 likes,
  Sun Aug 09 01:49:02,
  https://x.com/GeorgeMayer/status/2086268483378057272):
  @rough__sea Yeah so bad/good

- [reply] **@angerman** (moritz ✨, 2447 followers, 6 likes,
  Sun Aug 09 01:48:38,
  https://x.com/angerman/status/2086268382740201871):
  @rough__sea I still don’t know what it is. But my agent claims to know. I’m so
  conflicted.

- [reply] **@Jacob_A_Maynard** (Jacob Maynard, 14 followers, 2 likes,
  Sun Aug 09 01:39:40,
  https://x.com/Jacob_A_Maynard/status/2086266129429754065):
  @rough__sea yeah i think even just durable worker would have been a solid name
  lol

- [reply] **@HotAisle** (Hot Aisle, 5579 followers, 1 likes,
  Sun Aug 09 01:37:00,
  https://x.com/HotAisle/status/2086265455883477310):
  @rough__sea sendmail receives mail

- [reply] **@nextokens** (cowboy, 2090 followers, 8 likes,
  Sun Aug 09 01:36:47,
  https://x.com/nextokens/status/2086265404226244664):
  @rough__sea what makes them poorly named?

- [reply] **@polymorph3us** (polymorpheus, 31 followers, 1 likes,
  Sun Aug 09 01:01:07,
  https://x.com/polymorph3us/status/2086256424565256625):
  @rough__sea better name: "the last infra (compute & db) we'll ever need"

- [reply] **@_enzo_dev** (enzo, 66 followers, 0 likes,
  Sun Aug 09 01:00:16,
  https://x.com/_enzo_dev/status/2086256214422225261):
  @rough__sea I think Unique Worker is better

  There is one globally unique worker instance with a given ID where requests
  will be routed to, and its own unique storage.

- [reply] **@PrasVectorTech** (techVector, 316 followers, 0 likes,
  Sun Aug 09 00:43:26,
  https://x.com/PrasVectorTech/status/2086251978318041361):
  @rough__sea Honestly yeah, the name makes it sound like boring storage bins.
  But once you actually use it, you get why its genius. Terrible marketing,
  incredible tool. Id still recommend it to anyone, just gotta

- [reply] **@KingRomstar** (Rami, 813 followers, 0 likes,
  Sun Aug 09 00:42:38,
  https://x.com/KingRomstar/status/2086251773640015904):
  @rough__sea This is exactly what I thought when I saw your post but I didn't
  want to seem stupid so I didn't comment, lol.

- [reply] **@0x6080604052** (N, 986 followers, 5 likes,
  Sun Aug 09 00:28:44,
  https://x.com/0x6080604052/status/2086248275531723038):
  @rough__sea It’s quite literally a durable object

- [reply] **@gvkhna** (Gaurav Khanna, 4075 followers, 1 likes,
  Sun Aug 09 00:26:21,
  https://x.com/gvkhna/status/2086247676153348221):
  Everytime llm says make a durable requirement I wince.

  Will have to figure out how to manage billing run up with DOs before
  deploying, someone here getting bit by a runaway loop. Any help celld can
  provide in this department, managing infra isn’t worth the time cost anymore,
  deploy to cf and let it ride makes more sense.

- [reply] **@AdamAugustinsky** (Adam, 43 followers, 2 likes,
  Sun Aug 09 00:25:21,
  https://x.com/AdamAugustinsky/status/2086247426843709595):
  @rough__sea What would be the better name?

- [reply] **@tejashaveridev** (Tejas Haveri, 269 followers, 2 likes,
  Sun Aug 09 00:22:18,
  https://x.com/tejashaveridev/status/2086246659973849449):
  @rough__sea they’re durable, + bonus they’re objects!

- [reply] **@dok2001** (Dane Knecht 🦭, 42454 followers, 130 likes,
  Sat Aug 08 23:54:21,
  https://x.com/dok2001/status/2086239624985538648):
  @rough__sea Original name was Durable Agents

- [reply] **@rough__sea** (Ryan Dahl, 44799 followers, 57 likes,
  Sun Aug 09 00:07:36,
  https://x.com/rough__sea/status/2086242960304373942):
  @dok2001 oh man would have been great

- [quote] **@a1s0sa** (something hot and spicy and yummy, 322 followers, 3 likes,
  Sun Aug 09 15:48:43,
  https://x.com/a1s0sa/status/2086479797991960890):
  i’m afraid I still don’t know what they do

- [quote] **@jesseemana** (kagawa, 860 followers, 0 likes,
  Sun Aug 09 08:20:45,
  https://x.com/jesseemana/status/2086367062473982019):
  agreed

- [quote] **@ondrej_sh** (Ondrej, 144 followers, 2 likes,
  Sun Aug 09 07:43:25,
  https://x.com/ondrej_sh/status/2086357667870560568):
  yup, @CloudflareDev pushing it for many years, finally getting traction. Both
  name and the awkward DX are the fault of slow adoption

- [quote] **@kenwarner** (Ken Warner, 2369 followers, 0 likes,
  Sun Aug 09 02:54:01,
  https://x.com/kenwarner/status/2086284838923866622):
  it does everything! what's it called again? it's like magic! how does it work?
  it's magic! what's it called again??

- [quote] **@SivaramPg** (Sivaram Pandariganthan, 169 followers, 0 likes,
  Sun Aug 09 01:54:06,
  https://x.com/SivaramPg/status/2086269762036990016):
  Durable Executors would have been better. Could have branded it as DurEx or
  something like that.


## Thread: @flaviocopes — 838 likes, 20 replies, 6 quotes

https://x.com/flaviocopes/status/2085804730668699951

> Ryan Dahl just launched celld: self-hosted, distributed Durable Objects.
> One SQLite database per cell. S3-compatible storage. No separate database
> cluster or control plane.
> I looked at the architecture, tradeoffs, and where I’d use it:
> https://t.co/3uOcurnaIz

- [reply] **@brazsemz** (braz, 7 followers, 1 likes,
  Sun Aug 09 18:03:47,
  https://x.com/brazsemz/status/2086513789747466680):
  @flaviocopes on the parallel agents use case, I wonder at which scale this
  would happen with e.g. a postgres db:

  "Put a thousand agents on one shared database and that log stream becomes the
  scaling problem."

  articolo fantastico, grazie mille

- [reply] **@0xkron** (/kron, 241 followers, 0 likes,
  Sun Aug 09 14:57:39,
  https://x.com/0xkron/status/2086466946573255155):
  @flaviocopes Like ofc.  But why would you not just use a file system in this
  case?

- [reply] **@Yetee_** (Yeti -, 164 followers, 0 likes,
  Sun Aug 09 14:06:15,
  https://x.com/Yetee_/status/2086454012371431661):
  @flaviocopes Is this not just cloudflare services?

- [reply] **@remco_bos** (remco_bos, 202 followers, 0 likes,
  Sun Aug 09 13:47:18,
  https://x.com/remco_bos/status/2086449241749152104):
  @flaviocopes how does this compare to @rivet_dev? Durable Objects  is a great
  (actor) concept!

- [reply] **@chiubaca** (@chiubaca, 552 followers, 2 likes,
  Sun Aug 09 10:54:19,
  https://x.com/chiubaca/status/2086405709780935010):
  @flaviocopes Incredible write up, ive been using DO for a few things, but this
  made a few things click into place for me.

- [reply] **@flaviocopes** (flavio, 64424 followers, 0 likes,
  Sun Aug 09 11:21:02,
  https://x.com/flaviocopes/status/2086412432390390006):
  @chiubaca 🙏

- [reply] **@sxavity** (Samuel., 16 followers, 0 likes,
  Sun Aug 09 09:59:30,
  https://x.com/sxavity/status/2086391915487064083):
  @flaviocopes So basically elixir genserver on steroids

- [reply] **@infomiho** (Mihovil Ilakovac, 1772 followers, 8 likes,
  Sun Aug 09 07:49:46,
  https://x.com/infomiho/status/2086359267439714385):
  @flaviocopes I love the article and the fact there is a free course for every
  3 paragraphs 😄

- [reply] **@flaviocopes** (flavio, 64424 followers, 2 likes,
  Sun Aug 09 08:14:08,
  https://x.com/flaviocopes/status/2086365399226966039):
  @infomiho It’s endless!

- [reply] **@afifsohaili** (Afif | Programmer dad 🇲🇾🤲🏻🇵🇸, 2178 followers, 2 likes,
  Sun Aug 09 04:48:14,
  https://x.com/afifsohaili/status/2086313583319617930):
  @flaviocopes Your examples section down below are goldmines.

- [reply] **@jurlycat** (Jurly, 3493 followers, 1 likes,
  Sun Aug 09 03:37:33,
  https://x.com/jurlycat/status/2086295792944579050):
  @flaviocopes Cross-cell coordination is where the architecture gets expensive
  once workloads outgrow one cell.

- [reply] **@kingdrale** (Drazen, 77 followers, 0 likes,
  Sat Aug 08 16:20:04,
  https://x.com/kingdrale/status/2086125298475491771):
  @flaviocopes Really good article, the 3rd i read and finally i mostly
  understood. What i don't get yet, is when would you ever use this over say
  Rails or Laravel, which just have everything you need.

- [reply] **@yashone7** (Yashwanth Somayajula, 7 followers, 0 likes,
  Sat Aug 08 15:34:12,
  https://x.com/yashone7/status/2086113757122687196):
  @flaviocopes This is a lovely article, thank you for sharing it!

- [reply] **@MMIA18EMV** (Marc, 4 followers, 0 likes,
  Sat Aug 08 15:15:27,
  https://x.com/MMIA18EMV/status/2086109037397995683):
  @flaviocopes The one-SQLite-per-cell model is elegant for edge deployments;
  wonder how it handles consistency across regions without a control plane
  overhead.

- [reply] **@Chinoman10_** (Chinoman10, 1208 followers, 2 likes,
  Sat Aug 08 14:12:43,
  https://x.com/Chinoman10_/status/2086093252541682114):
  @flaviocopes If only it used Turso's SQLite and Bun instead of V8 🙄
  But maybe I'm just being ignorant 😅🫠

- [reply] **@CosmicEggEarth** (CosmicEgg.Earth, 874 followers, 4 likes,
  Sat Aug 08 07:09:12,
  https://x.com/CosmicEggEarth/status/2085986667995787526):
  @flaviocopes I've been writing these systems for decades, and a couple of my
  personal ones are exactly SQLite-enabled containers...

  ...good luck.

  I don't know many who can pull this off. It's really difficult to reason
  about. Easy to write a prototype, yes, but not the real use cases.

- [reply] **@guruprasath** (Guru Prasath A, 1198 followers, 0 likes,
  Sat Aug 08 07:09:05,
  https://x.com/guruprasath/status/2085986640153960750):
  @flaviocopes Well expected

- [reply] **@hussainanjar** (Hussain Fakhruddin, 1403 followers, 0 likes,
  Sat Aug 08 05:18:09,
  https://x.com/hussainanjar/status/2085958724087365761):
  @flaviocopes One SQLite per cell with no control plane, clean design.

- [reply] **@jordanrstout** (j, 141 followers, 3 likes,
  Sat Aug 08 04:58:32,
  https://x.com/jordanrstout/status/2085953786443374660):
  @flaviocopes Did you look at it or a guy named Claude or Gipity?

- [reply] **@awksedgreep** (awksedgreep, 341 followers, 10 likes,
  Sat Aug 08 04:10:04,
  https://x.com/awksedgreep/status/2085941587759001621):
  @flaviocopes Great idea.  Love everything except the use of JS.  If only there
  was a language designed for such tasks.  Oh wait.

- [reply] **@uripont_** (Oriol Pont, 144 followers, 1 likes,
  Fri Aug 07 20:21:02,
  https://x.com/uripont_/status/2085823553543237957):
  @flaviocopes really interesting, thanks for sharing

- [quote] **@infomiho** (Mihovil Ilakovac, 1772 followers, 0 likes,
  Mon Aug 10 08:27:36,
  https://x.com/infomiho/status/2086731176358617525):
  Make sure to check out @flaviocopes article for a more in depth dive
  https://t.co/0DxAlEPlXX

- [quote] **@bekzodnj** (Bekzod Jon 🧃, 33 followers, 0 likes,
  Sun Aug 09 20:13:04,
  https://x.com/bekzodnj/status/2086546322409046341):
  wait, durable objects live entirely on S3??

- [quote] **@advait3000** (Advait Shinde, 490 followers, 0 likes,
  Sun Aug 09 18:28:29,
  https://x.com/advait3000/status/2086520005349515378):
  Using S3 CAS doesn't actually prevent split-brain *execution*.

  Two nodes can believe they own the same cell and execute concurrently,
  particularly under clock skew.

  CAS can prevent them from both committing state but it can't prevent both from
  triggering side effects.

- [quote] **@mneves75** (Marcus Neves, 514 followers, 3 likes,
  Sun Aug 09 12:08:17,
  https://x.com/mneves75/status/2086424324416708727):
  This post on Durable Objects and @rough__sea’s celld is excellent.

- [quote] **@steren** (Steren, 11849 followers, 89 likes,
  Sun Aug 09 04:11:23,
  https://x.com/steren/status/2086304309164294266):
  Excellent reading about Durable Objects and @rough__sea's celld.

- [quote] **@guruprasath** (Guru Prasath A, 1198 followers, 28 likes,
  Sat Aug 08 22:30:33,
  https://x.com/guruprasath/status/2086218535190004115):
  @alexhillman Check this out. Pretty good write up.


## Thread: @farhanhelmycode — 388 likes, 13 replies, 3 quotes

https://x.com/farhanhelmycode/status/2085742226110357927

> I experiment with Celld + RustFS + Deepseek v4 flash everything running on
> LOCAL and built this realtime multi agent collaboration platform for agents to
> collab and write some documents

> It can create 1 reviewer agent and two writer all powered by celld + rustfs +
> pi, you can see it working realtime by using websocket function from celld

- [reply] **@AIAlphaByMario** (AI Alpha By Mario, 3 followers, 0 likes,
  Sat Aug 08 11:12:46,
  https://x.com/AIAlphaByMario/status/2086047963646980292):
  @farhanhelmycode Running the reviewer + writer loop locally is the interesting
  part here. How’s the latency with three agents?

- [reply] **@niftynathanj** (nathaniel, 354 followers, 0 likes,
  Sat Aug 08 07:40:11,
  https://x.com/niftynathanj/status/2085994466221895889):
  @farhanhelmycode nice work

- [reply] **@rocketrene1** (René, 64 followers, 0 likes,
  Sat Aug 08 06:40:01,
  https://x.com/rocketrene1/status/2085979326625759481):
  @farhanhelmycode is it opensource ?

- [reply] **@wangjie2023** (老王视觉, 3101 followers, 0 likes,
  Sat Aug 08 03:30:22,
  https://x.com/wangjie2023/status/2085931597006819839):
  @farhanhelmycode 全本地跑多智能体，就是吃配置，但实验结果太值了。

- [reply] **@aiseomastery** (AI Mastery Guide, 3249 followers, 0 likes,
  Sat Aug 08 03:21:51,
  https://x.com/aiseomastery/status/2085929453772034391):
  @farhanhelmycode Running the whole multi agent setup fully local is a great
  experiment.

- [reply] **@moebious** (Kevin Vicent, 847 followers, 0 likes,
  Sat Aug 08 02:27:48,
  https://x.com/moebious/status/2085915854638620985):
  @farhanhelmycode This is great Farhan, keep on it

- [reply] **@ajaxdavis** (Ajax Davis, 3068 followers, 0 likes,
  Sat Aug 08 01:38:29,
  https://x.com/ajaxdavis/status/2085903442585980950):
  @farhanhelmycode nice setup

- [reply] **@hazreh** (haz 🦋 @haz.re, 387 followers, 0 likes,
  Sat Aug 08 00:44:53,
  https://x.com/hazreh/status/2085889952047317088):
  @farhanhelmycode this is pretty cool but I assume Durable Objects in their
  nature are limited to Javascript right?

- [reply] **@badcodeman** (rip, 13 followers, 0 likes,
  Sat Aug 08 00:26:37,
  https://x.com/badcodeman/status/2085885358449811878):
  @farhanhelmycode Very nice

- [reply] **@tom_mulkins** (Tom in Tampa, 339 followers, 0 likes,
  Fri Aug 07 18:11:14,
  https://x.com/tom_mulkins/status/2085790887737471269):
  @farhanhelmycode Huh. This is very interesting. Can I ask hardware used here?

- [reply] **@Bullieonchain** (Bullie, 3252 followers, 5 likes,
  Fri Aug 07 16:37:08,
  https://x.com/Bullieonchain/status/2085767208479707281):
  @farhanhelmycode are you aware they made this @rough__sea to support your
  projects? it has been there for some time and you can collect your fees via pf
  using your git. There is already 60 solana that were generated by the team
  that worked on this.

  https://t.co/e9hyaH1US2

- [reply] **@the_trono** (Ex_Machina, 85 followers, 0 likes,
  Fri Aug 07 15:56:17,
  https://x.com/the_trono/status/2085756925111894055):
  @farhanhelmycode This is good

- [quote] **@1dolinski** (CHRIS DOLINSKI, 2541 followers, 3 likes,
  Sat Aug 08 16:03:28,
  https://x.com/1dolinski/status/2086121122718703647):
  few setups I'm trying today

  magnitude @tomgreenwald
  https://t.co/8rkwHoNaZu

  celld + rustfs + (local model) @farhanhelmycode
  https://t.co/KbJ51NOV7D

- [quote] **@moebious** (Kevin Vicent, 847 followers, 0 likes,
  Sat Aug 08 02:26:55,
  https://x.com/moebious/status/2085915632516633054):
  This is a great example of multi agent collaboration using Celld. Very
  enlightening.


## Thread: @jpschroeder — 1404 likes, 40 replies, 12 quotes

https://x.com/jpschroeder/status/2085099179110703584

> celld might be the most important architecture project of the year.

> Ryan Dahl's  latest project brings Durable Objects, Cloudflare’s
> compute/SQLite primitive (which is perfect for building cloud agents) out of
> the orange cloud and into any environment.

> For those of you who don’t spend your waking (and sleeping) hours perfecting
> cloud agents (ahem, https://t.co/ci5QJtgUSj mentioned), let me fill you in on
> some of the challenges involved and why Durable Objects are such a
> breakthrough for agents:

> 1. Thread isolation. Every agent thread needs its own execution environment.
> Compute, memory, and storage need to be unique per agent, even per sub-agent.
> This has led many folks down the very dark and nasty path of “sandboxes”:
> Docker, Kubernetes, VPSs, and a slew of other unholy tooling altogether unfit
> for the job.

> Durable Objects on the other hand, are like little primitives with distinct
> compute, their own memory, an HTTP handler, a WebSocket handler, and a SQLite
> database. A “cold” start is measured in tens of milliseconds, and you can run
> dozens of these in parallel on a single thread. Perfect for agents.

> 2. Storage. Agents produce a ton of data. So much data that logging becomes a
> significant bottleneck for any agentic platform. Durable Objects again solve
> this problem by distributing writes across distinct threads.

> Each thread—or agent—can be feverishly writing logs and storing data in its
> local SQLite database without running into table locks, because each database
> is distinct to that thread.

> 3. I/O. Agents need to be connected to the outside world—and, ideally, to you.
> Durable Objects also solve this by providing a fetch handler that accepts HTTP
> requests and WebSocket connections, along with a unique hibernation API that
> allows the object to hold a connection while being shut down.

> You can think of them almost like tiny little servers.

> So why doesn’t everyone build on Durable Objects?

> Honestly, more people should. Frankly, Cloudflare has struggled to explain
> this primitive to developers. But Durable Objects also have an Achilles’ heel:
> they only run on… Cloudflare.

> Cloudflare is a great hosting provider, and I personally use their services
> all the time. But building a product that can run on only one hosting provider
> isn’t a proposition many CTOs want to sign up for.

> Enter celld.

> Now you can use the same primitive, with the same API and the same benefits,
> in any cloud, anywhere.

> Thank you again, @rough__sea.

- [reply] **@rusabuilds** (rusa, 366 followers, 0 likes,
  Sat Aug 08 15:28:11,
  https://x.com/rusabuilds/status/2086112241401938217):
  @jpschroeder the part worth watching is cold start. an isolate boots in
  milliseconds but the sqlite it needs still has to come down from object
  storage first, so the second request looks great and the first one carries the
  whole latency budget for that region.

- [reply] **@stillpointlab** (Stillpoint Lab, 7 followers, 0 likes,
  Fri Aug 07 21:44:32,
  https://x.com/stillpointlab/status/2085844566771699728):
  @jpschroeder I'm interested in the idea, but I'm skeptical about the runtime.
  I'll check back in a couple of years to see.

- [reply] **@jpschroeder** (Justin Schroeder, 10326 followers, 0 likes,
  Fri Aug 07 22:08:54,
  https://x.com/jpschroeder/status/2085850700890673376):
  @stillpointlab A couple years!? 😂 well all be uploaded into space tubes by
  then

- [reply] **@stillpointlab** (Stillpoint Lab, 7 followers, 0 likes,
  Fri Aug 07 22:13:27,
  https://x.com/stillpointlab/status/2085851845172617444):
  @jpschroeder I had the Canada tax agency come to verify some tax filings, the
  lady showed me her screen and she was running some mainframe software that was
  probably still running COBOL.

- [reply] **@AIAppsAPI** (AI Apps API, 80 followers, 0 likes,
  Thu Aug 06 22:05:09,
  https://x.com/AIAppsAPI/status/2085487368577110505):
  The single writer guarantee per object is the part that does not get enough
  credit here. Most of the pain with subagents sharing memory is really a
  concurrent write problem, and sandboxes never solved that, they isolated the
  compute and left the state race fully intact.

  Getting that primitive out from behind one vendor is the actually interesting
  move.

- [reply] **@rohit_jsfreaky** (Rohit Kashyap, 873 followers, 0 likes,
  Thu Aug 06 13:18:37,
  https://x.com/rohit_jsfreaky/status/2085354859986067617):
  @jpschroeder big claim. whats the part that makes it architecture rather than
  another runtime?

- [reply] **@__itsmesiya** (Siya, 333 followers, 0 likes,
  Thu Aug 06 13:15:35,
  https://x.com/__itsmesiya/status/2085354097738387756):
  @jpschroeder no idea what this is but the confidence has me curious

- [reply] **@OskarKa29225279** (OskarK, 365 followers, 0 likes,
  Thu Aug 06 12:23:08,
  https://x.com/OskarKa29225279/status/2085340898762637587):
  @jpschroeder @bunjavascript you on this guys

- [reply] **@cfabetterworld** (Hunt Ethan, 26 followers, 0 likes,
  Thu Aug 06 09:47:52,
  https://x.com/cfabetterworld/status/2085301823942930755):
  @jpschroeder @samgoodwin89 support for this in alchemy would be dope!

- [reply] **@MarkGavalda** (Mark Gavalda, 1700 followers, 1 likes,
  Thu Aug 06 07:30:05,
  https://x.com/MarkGavalda/status/2085267150676074879):
  Justin, I'm curious: in my understanding a Durable Object is a JavaScript/WASM
  runtime. You cannot pip install inside one, run a compiler, spawn a shell, or
  execute an arbitrary binary. That's great and super useful for conversational
  agents, orchestrators, and API-calling workflow agents for example... but it
  doesn't reach code-execution agents at all? Then you're back to using
  sandboxes... no?

- [reply] **@jpschroeder** (Justin Schroeder, 10326 followers, 3 likes,
  Thu Aug 06 11:12:36,
  https://x.com/jpschroeder/status/2085323148396732765):
  @MarkGavalda Dynamic workers are for arbitrary code execution

- [reply] **@martindonadieu** (🧞‍♂️Martin Donadieu - oss/acc, 11484 followers, 2 likes,
  Thu Aug 06 07:24:53,
  https://x.com/martindonadieu/status/2085265839201165336):
  @jpschroeder This might make durable objects finally understand to all and a
  great deal for @Cloudflare
  I wish also they learn from it and make it way cheaper to run.
  Currently each time I benchmark it it way too expensive compared to a monolith

- [reply] **@cooleylabs** (Cooley Labs, 36 followers, 0 likes,
  Thu Aug 06 06:35:17,
  https://x.com/cooleylabs/status/2085253360329056275):
  @jpschroeder Sounds cool.

- [reply] **@dctanner** (Damien C. Tanner, 5237 followers, 1 likes,
  Thu Aug 06 05:59:48,
  https://x.com/dctanner/status/2085244427769893216):
  @jpschroeder @ade_oshineye This is great to see. We built @usetoyo fully on
  DOs and honestly I dunno how people manage to scale without them

- [reply] **@n13** (Nikolaus | Quantus, 3771 followers, 0 likes,
  Thu Aug 06 05:48:43,
  https://x.com/n13/status/2085241639375876468):
  @jpschroeder @grok no one has time to read this, give me a one sentence
  summary

- [reply] **@lachu536** (Lachu, 5 followers, 0 likes,
  Thu Aug 06 05:29:08,
  https://x.com/lachu536/status/2085236712830386340):
  @jpschroeder underrated bit is durable objects solve state for agents almost
  by accident. one addressable object with its own sqlite is what everyone's
  been rebuilding badly on redis and a queue. taking it off one vendor is the
  actual unlock, that primitive was the reason people stayed

- [reply] **@DatawithAkshay** (Akshay Ravirala | Data & AI Systems, 363 followers, 0 likes,
  Thu Aug 06 05:27:46,
  https://x.com/DatawithAkshay/status/2085236369165607358):
  @jpschroeder Durable Objects solving 'one thing owns this state' is underrated
  as a pattern, not just a Cloudflare feature. Most teams reach for a
  distributed lock before they try single-writer-per-key, and locks are where
  agent platforms actually go to die under load.

- [reply] **@sethgho** (Seth Gholson, 572 followers, 18 likes,
  Thu Aug 06 04:20:45,
  https://x.com/sethgho/status/2085219503252615670):
  @jpschroeder @rough__sea I migrated a few projects to celld tonight. Flawless
  transition. Massive memory savings on my homelab. Very very bullish!

- [reply] **@hottubjohn** (John, 297 followers, 0 likes,
  Thu Aug 06 02:49:20,
  https://x.com/hottubjohn/status/2085196497436418513):
  @jpschroeder Very very cool

- [reply] **@swalker326** (ShaneCodes, 1276 followers, 0 likes,
  Thu Aug 06 02:18:24,
  https://x.com/swalker326/status/2085188712128749674):
  I love durable objects, and this project is awesome. That being said I’ve
  noticied that in this industry we treat every new hotness like a ground
  breaking revelation that’s a silver bullet to solve all your problems. DO’s
  have their own problem set, they do solve a lot, but distributed systems are
  super hard to manage and migrate. Observability is a big challenge, collecting
  data from across all do’s is agony, ie how many DO’s are running right now or
  pulling data out of the DO’s.

  Also durable objects have bindings in cloudflare, which makes cross worker
  communication lighting fast, http requests are literally blocked between
  workers on cloudflare because you should use bindings. How is this addressed?
  I’m still learning these pain points and how to properly manage them. Just
  anyone reach for this as the answer, know that it’s just trading problem sets.
  Again I’m hardcore DO pilled, I use them for everything, part of me feels like
  I lifted and shifted my problem set to a different part of the app though.

- [reply] **@eimen0** (eimen, 726 followers, 0 likes,
  Thu Aug 06 02:12:27,
  https://x.com/eimen0/status/2085187213797548380):
  @jpschroeder @0xRaduan wdyt

- [reply] **@munawar2434** (Munawar Shah, 230 followers, 1 likes,
  Thu Aug 06 01:48:18,
  https://x.com/munawar2434/status/2085181136880488537):
  @jpschroeder @elianiva_ Thanks learnt something. How does one run git though
  in a durable object or attach a drive like archil or https://t.co/8v01P2LBl3?

- [reply] **@sheathinkler** (🇺🇸captain america 🇺🇸, 365 followers, 3 likes,
  Thu Aug 06 01:43:29,
  https://x.com/sheathinkler/status/2085179923250225255):
  @jpschroeder very excited to get this added to my context-pack agent dispatch
  function in contextlattice. At least in relevant cases.

  successfully dispatched agent from my Mac to Linux node and back first time
  today!

  https://t.co/ZpRqkFRnzU

- [reply] **@luyileo** (Leo Lu, 80 followers, 0 likes,
  Thu Aug 06 01:20:20,
  https://x.com/luyileo/status/2085174097097765271):
  @jpschroeder The deeper win is failure-domain alignment: one agent, one
  durable state boundary. That makes replay, migration, and blast-radius
  accounting simpler than treating isolation and persistence as separate
  subsystems

- [reply] **@attributeshift** (gavin, 70 followers, 0 likes,
  Thu Aug 06 00:57:16,
  https://x.com/attributeshift/status/2085168294911254649):
  @jpschroeder what happened to that open source DO guy? is this any different?

- [reply] **@Checkm3out** (El Guapo, 75 followers, 0 likes,
  Thu Aug 06 00:42:19,
  https://x.com/Checkm3out/status/2085164533237113056):
  @jpschroeder @rough__sea If I read the docs correctly you can run this on
  cloudflare because r2 is not supported?

- [reply] **@Chinoman10_** (Chinoman10, 1208 followers, 0 likes,
  Thu Aug 06 00:34:14,
  https://x.com/Chinoman10_/status/2085162497426804939):
  @jpschroeder Very interesting indeed 👀

- [reply] **@jkpelaez** (jkpelaez, 598 followers, 2 likes,
  Wed Aug 05 23:53:41,
  https://x.com/jkpelaez/status/2085152291787841675):
  @jpschroeder Thanks for sharing that, I need to incorporate that into
  @aimaestro23 so each agent that is managed stop depending host infrastructure
  and sharing resources like memory, etc.

- [reply] **@gridpane** (Patrick Gallagher, 1536 followers, 5 likes,
  Wed Aug 05 23:44:30,
  https://x.com/gridpane/status/2085149980948336910):
  @jpschroeder And Apache 2.0 yeah?

  Which means a bunch of infra companies can flood the zone and help derisk the
  solo vendor.

  FTR I think Cloudflare is amazing and I regularly bet my company and my
  clients services on CF getting things right 24/7/365.

- [reply] **@samarmstrongx** (Sam, 11 followers, 2 likes,
  Wed Aug 05 23:38:41,
  https://x.com/samarmstrongx/status/2085148519430607057):
  @jpschroeder I love DO for agents. I’ve been making this argument regarding
  the sandbox fixation. Over the top for a lot of use cases. Will check this
  out.

- [reply] **@wgw_eth** (WGW ☂️ oss/acc, 4328 followers, 1 likes,
  Wed Aug 05 23:26:38,
  https://x.com/wgw_eth/status/2085145487208820965):
  @jpschroeder madness.. 🤯😍

  what you think: DO per thread? It does make sense, right? It's not.. "too
  much". I suspect you're doing something similar with the few specialized
  agents you have in the StandardAgents fleet. Right?

- [reply] **@jpschroeder** (Justin Schroeder, 10326 followers, 4 likes,
  Wed Aug 05 23:43:56,
  https://x.com/jpschroeder/status/2085149837477937380):
  @wgw_eth yes, ~ DO per thread is right

- [reply] **@shzhv13** (Ilman Shazhaev, 10152 followers, 1 likes,
  Wed Aug 05 23:15:00,
  https://x.com/shzhv13/status/2085142555809730846):
  @jpschroeder running persistent state across distributed nodes without relying
  on a single host provider makes local architecture setup much cleaner

- [reply] **@ejc3** (EJ Campbell, 728 followers, 2 likes,
  Wed Aug 05 22:46:16,
  https://x.com/ejc3/status/2085135327711396035):
  @jpschroeder How is storage an innovation here? It’s SQLite. There’s no table
  locks on most storage systems.

- [reply] **@jpschroeder** (Justin Schroeder, 10326 followers, 13 likes,
  Wed Aug 05 23:47:44,
  https://x.com/jpschroeder/status/2085150795213750458):
  @ejc3 the concurrency just hasn't bit you yet, friend!

- [reply] **@ejc3** (EJ Campbell, 728 followers, 2 likes,
  Thu Aug 06 00:05:43,
  https://x.com/ejc3/status/2085155319655841873):
  @jpschroeder Every other database supports concurrent writes. And SQLite
  implemented sanely is sharded per user.

- [reply] **@Frown360Turn** (RyanQuinn, 54 followers, 0 likes,
  Wed Aug 05 22:14:14,
  https://x.com/Frown360Turn/status/2085127263667064967):
  @jpschroeder Instantly interested.
  I ♥️ me some Cloudflare & I think this actually weirdly helps them out w/
  wrangler compat.
  Most ppl I talk to are scared about lock-in for CF.
  This gives potential self-host escape hatch to DO's; 1 of the harder things to
  find a simple 1-for-1 swap-in of.

- [reply] **@delali** (Delali, 329 followers, 2 likes,
  Wed Aug 05 22:09:29,
  https://x.com/delali/status/2085126069468701144):
  @jpschroeder This is genuinely very clever, but I would still not close the
  doors on sandboxes just yet.

- [reply] **@mziehlke** (Mac Ziehlke, 174 followers, 2 likes,
  Wed Aug 05 21:49:41,
  https://x.com/mziehlke/status/2085121086375567375):
  @jpschroeder This is super cool, I need to test my Edgepod with it.

  https://t.co/Vcb025BzQ9

- [reply] **@SilentHacks0** (haruka, 23 followers, 3 likes,
  Wed Aug 05 21:15:12,
  https://x.com/SilentHacks0/status/2085112407760703835):
  @jpschroeder Why the hate against sandboxes? MicroVMs like Firecracker seem to
  be pretty standard

- [reply] **@jpschroeder** (Justin Schroeder, 10326 followers, 7 likes,
  Wed Aug 05 21:18:38,
  https://x.com/jpschroeder/status/2085113274928885801):
  @SilentHacks0 It slices the cake at a lower layer is all.

- [reply] **@SilentHacks0** (haruka, 23 followers, 0 likes,
  Wed Aug 05 21:28:51,
  https://x.com/SilentHacks0/status/2085115842233082197):
  @jpschroeder Sorry not meant as a dig haha. I’m working on something that
  needs agent-isolation so thought you may have some wisdom. Interested in
  trying it out regardless

- [reply] **@itsnoahd** (Noah, 3120 followers, 7 likes,
  Wed Aug 05 21:02:50,
  https://x.com/itsnoahd/status/2085109297273253923):
  @jpschroeder Super long time fan of my friends at rivet @NathanFlurry

  Need to see how this works too

- [reply] **@Jonovono** (jordan, 279 followers, 10 likes,
  Wed Aug 05 20:36:37,
  https://x.com/Jonovono/status/2085102699880829388):
  @jpschroeder This vs Rivet? https://t.co/b18SyPOAmM

- [reply] **@jpschroeder** (Justin Schroeder, 10326 followers, 18 likes,
  Wed Aug 05 20:52:03,
  https://x.com/jpschroeder/status/2085106581536907466):
  @Jonovono This is straight DO, rivet is a less compatible but similar
  abstraction layer that can run *on* DO or other stacks

- [reply] **@0xBOYD** (Boyd, 853 followers, 6 likes,
  Wed Aug 05 20:26:28,
  https://x.com/0xBOYD/status/2085100146858049882):
  @jpschroeder Celld? Sold!

- [reply] **@jpschroeder** (Justin Schroeder, 10326 followers, 0 likes,
  Wed Aug 05 20:27:44,
  https://x.com/jpschroeder/status/2085100463527973214):
  @0xBOYD i see what you did there

- [reply] **@jpschroeder** (Justin Schroeder, 10326 followers, 16 likes,
  Wed Aug 05 20:26:07,
  https://x.com/jpschroeder/status/2085100057666228691):
  https://t.co/fTYcofwh8Z

- [quote] **@coolifyio** (Coolify, 17436 followers, 50 likes,
  Fri Aug 07 17:43:57,
  https://x.com/coolifyio/status/2085784022400057835):
  Soon you'll be able to deploy Celld with Coolify (a one-click template is on
  the way). https://t.co/B4BW7k0oSD

- [quote] **@BraidpointTech** (Braidpoint, 148 followers, 0 likes,
  Thu Aug 06 19:59:32,
  https://x.com/BraidpointTech/status/2085455755184857577):
  This is something everyone interested in ahentic systems should be interested
  in.

- [quote] **@0xkron** (/kron, 241 followers, 0 likes,
  Thu Aug 06 16:59:08,
  https://x.com/0xkron/status/2085410356935987638):
  you can run a thousand agents on a normal server . dont overtaking it . the
  bottleneck is the LLM authored harness not the platform

- [quote] **@DarkeTech** (Darke Technology, 127 followers, 0 likes,
  Thu Aug 06 15:25:40,
  https://x.com/DarkeTech/status/2085386834176004218):
  One of the best write-ups I've read for another person's program. ODO (Open
  Durable Objects) is where Agent Dev will thrive.

- [quote] **@bvsrao01** (Venkat, 19 followers, 0 likes,
  Thu Aug 06 13:26:45,
  https://x.com/bvsrao01/status/2085356906667983269):
  awesome - exactly what I was looking for :)

- [quote] **@skywalkerr0x** (Haroon, 71 followers, 2 likes,
  Thu Aug 06 10:56:08,
  https://x.com/skywalkerr0x/status/2085319002377891895):
  So durable objects are the new  thing after sandboxes

- [quote] **@JohnKoepi** (Ivan Prisyazhnyy @johnkoepi@discuss.systems +, 890 followers, 1 likes,
  Thu Aug 06 09:00:10,
  https://x.com/JohnKoepi/status/2085289819190534297):
  What it does again?

- [quote] **@nuroctane** (▓, 71 followers, 0 likes,
  Thu Aug 06 05:44:49,
  https://x.com/nuroctane/status/2085240656587317691):
  oh i love this. glazed, but i love it. pause.

- [quote] **@sull** (sull, 4871 followers, 0 likes,
  Thu Aug 06 01:31:38,
  https://x.com/sull/status/2085176941695422932):
  touché.

- [quote] **@ouachitalabs** (John, 25 followers, 0 likes,
  Thu Aug 06 00:36:32,
  https://x.com/ouachitalabs/status/2085163075934580988):
  I used durable objects as the fundamental building block for
  https://t.co/6iaKguLUMi it is such a great way to build agents

- [quote] **@attentionpleese** (Syed, 48 followers, 1 likes,
  Thu Aug 06 00:01:55,
  https://x.com/attentionpleese/status/2085154364331593864):
  I’ve been a huge proponent of Durable objects ever since I  discovered them. I
  love Cloudflare but the vendor lock  was real. Not anymore. There’s no more
  excuse. It’s the future for agents.

- [quote] **@wgw_eth** (WGW ☂️ oss/acc, 4328 followers, 2 likes,
  Wed Aug 05 23:21:10,
  https://x.com/wgw_eth/status/2085144111053476337):
  Ry is just like always..

  he drops things.. and this one is madness.

  like.. WTF 😂🤯

  https://t.co/4MSxXj3Jp4 is sick! https://t.co/dgrAoIsYR5


## Thread: @rough__sea — 1120 likes, 31 replies, 7 quotes

https://x.com/rough__sea/status/2085059791538532857

> celld is kinda the holy grail of application platforms - the only database you
> need is S3 https://t.co/h3p4uDvgHG

- [reply] **@sofuckworld** (文艺青年, 2 followers, 0 likes,
  Mon Aug 10 06:06:01,
  https://x.com/sofuckworld/status/2086695546157453436):
  @rough__sea I'm a bit confused — does one celld instance only run one worker?
  Since Deno Deploy and other runtimes already support WinterCG, I'm wondering
  what advantages celld provides over them.

- [reply] **@LevDubinets** (Lev, 282 followers, 0 likes,
  Fri Aug 07 11:51:44,
  https://x.com/LevDubinets/status/2085695383078846862):
  @rough__sea Do you plan to support the cloudflare workers kv api as well? Or
  do you already support it?

- [reply] **@theephoenix24** (Chaitanya Sharma, 8 followers, 0 likes,
  Fri Aug 07 11:14:16,
  https://x.com/theephoenix24/status/2085685955692753206):
  @rough__sea couldn't agree more, s3 is now the default storage layer for
  nearly every usecase.

- [reply] **@tuananh_org** (🦄 Tuan-Anh Tran, 654 followers, 0 likes,
  Fri Aug 07 02:56:02,
  https://x.com/tuananh_org/status/2085560571701977583):
  @rough__sea This is amazing. Congrats

- [reply] **@junaid_1460** (/home/junaid, 36 followers, 0 likes,
  Thu Aug 06 18:17:12,
  https://x.com/junaid_1460/status/2085430002632507680):
  @rough__sea @grok  what are some use-cases for this ?

- [reply] **@maurya_ian** (Udayan Maurya, 71 followers, 0 likes,
  Thu Aug 06 16:41:02,
  https://x.com/maurya_ian/status/2085405801276223851):
  @rough__sea will deno org pivot to be provider of this?

- [reply] **@zachrip_** (Zach, 136 followers, 0 likes,
  Thu Aug 06 16:24:40,
  https://x.com/zachrip_/status/2085401683190743287):
  @rough__sea Are these safe to run without any other layers of defense? I so
  badly want to use durable objects for agents but we are an AWS shop.

- [reply] **@rbbydotdev** (rbbydotdev, 207 followers, 0 likes,
  Thu Aug 06 09:57:32,
  https://x.com/rbbydotdev/status/2085304254877807066):
  @rough__sea 🙌 Going to have to hook this up to https://t.co/rF8JL9C7oH

- [reply] **@ycmjason** (YCM Jason, 818 followers, 1 likes,
  Thu Aug 06 09:42:37,
  https://x.com/ycmjason/status/2085300503391486251):
  @rough__sea will this become part of deno deploy soon?

- [reply] **@gvkhna** (Gaurav Khanna, 4075 followers, 0 likes,
  Thu Aug 06 07:30:38,
  https://x.com/gvkhna/status/2085267286848635177):
  @rough__sea Great for data lake too!

  https://t.co/0KciHsnWg1

- [reply] **@__itsmesiya** (Siya, 333 followers, 0 likes,
  Thu Aug 06 05:24:42,
  https://x.com/__itsmesiya/status/2085235595518108143):
  @rough__sea way over my head but the idea of only needing one database sounds
  nice

- [reply] **@rohit_jsfreaky** (Rohit Kashyap, 873 followers, 0 likes,
  Thu Aug 06 05:23:08,
  https://x.com/rohit_jsfreaky/status/2085235200058118370):
  @rough__sea one database for everything sounds great until you need a query it
  was never designed for. hows it handle joins?

- [reply] **@shill_collin** (Collin Shill, 214 followers, 0 likes,
  Thu Aug 06 03:15:10,
  https://x.com/shill_collin/status/2085202996095225960):
  @rough__sea ya this is really cool.

- [reply] **@renatocron** (Renato CRON☕🐪, 80 followers, 0 likes,
  Thu Aug 06 02:50:41,
  https://x.com/renatocron/status/2085196838081032696):
  @rough__sea I did not tested yet, but so a cellid is the 4mb overhead right?
  So it's less per db / per thread? If so, 100k threads is much cheaper to run
  than I expected. My use case is replacing complex flink jobs that do time
  series analysis and sometimes schedules (no data for X minutes)

- [reply] **@farhanhelmycode** (Farhan Helmy, 3590 followers, 0 likes,
  Wed Aug 05 23:11:29,
  https://x.com/farhanhelmycode/status/2085141674519674934):
  @rough__sea Is there any self hosted Object storage that you recommend to pair
  it with

- [reply] **@thedatadavis** (Chris Davis, 804 followers, 0 likes,
  Wed Aug 05 19:58:14,
  https://x.com/thedatadavis/status/2085093041828921404):
  @rough__sea 🤔

- [reply] **@user00000086859** (user00000001, 3 followers, 0 likes,
  Wed Aug 05 19:49:29,
  https://x.com/user00000086859/status/2085090837806084232):
  @rough__sea Can you do the Cloudflare caches api too 😅 for like varnish

- [reply] **@user00000086859** (user00000001, 3 followers, 0 likes,
  Wed Aug 05 19:48:07,
  https://x.com/user00000086859/status/2085090495924215882):
  @rough__sea Indeed, wanted this for ages, thanks

- [reply] **@yordisprieto** (Yordis Prieto, 1067 followers, 0 likes,
  Wed Aug 05 19:31:56,
  https://x.com/yordisprieto/status/2085086422118105209):
  @rough__sea Do you mean a KV for a given stream of bytes? Or actually AWS S3?

- [reply] **@parquetgood** (ariel, 151 followers, 1 likes,
  Wed Aug 05 19:31:42,
  https://x.com/parquetgood/status/2085086362705809671):
  @rough__sea S3+parquet = bliss and happiness

- [reply] **@lucperkins** (Luc Perkins, 3199 followers, 7 likes,
  Wed Aug 05 19:29:23,
  https://x.com/lucperkins/status/2085085781006155897):
  @rough__sea What would be like an ideal application for this?

- [reply] **@rough__sea** (Ryan Dahl, 44799 followers, 16 likes,
  Wed Aug 05 20:41:50,
  https://x.com/rough__sea/status/2085104010751877261):
  @lucperkins multiplayer games - lots of real-time connections
  any system with lots of agents (one per cell)
  or just a well designed traditional web app that is properly sharded to scale

- [reply] **@lucperkins** (Luc Perkins, 3199 followers, 0 likes,
  Wed Aug 05 20:49:50,
  https://x.com/lucperkins/status/2085106023329620186):
  @rough__sea Makes sense. And if it can ably handle a multiplayer game it can
  probably do... just about anything. Will explore.

- [reply] **@yzuyr** (ryuz, 279 followers, 1 likes,
  Wed Aug 05 19:20:41,
  https://x.com/yzuyr/status/2085083588614148514):
  @rough__sea can't wait to use it for durable workflows in my
  https://t.co/YGDf7pl7nN

- [reply] **@jpschroeder** (Justin Schroeder, 10326 followers, 7 likes,
  Wed Aug 05 19:15:34,
  https://x.com/jpschroeder/status/2085082300815986777):
  @rough__sea it looks really awesome. How compatible is it with the Durable
  Object API? websockets/hybernation/rpc?

- [reply] **@rough__sea** (Ryan Dahl, 44799 followers, 26 likes,
  Wed Aug 05 19:19:55,
  https://x.com/rough__sea/status/2085083397756694908):
  @jpschroeder very compatible - all supported
  https://t.co/pFL4Y5YXZz

- [reply] **@butaji** (Vitaly Baum, 949 followers, 0 likes,
  Wed Aug 05 18:37:20,
  https://x.com/butaji/status/2085072680181469336):
  @rough__sea Oh yeah! Recently moved around 60G from bloated postgres to S3,
  almost no degradation in UX

- [reply] **@NFS__21** (Nafees Nazik, 234 followers, 6 likes,
  Wed Aug 05 18:36:26,
  https://x.com/NFS__21/status/2085072454607921483):
  @rough__sea is it using litestream for replication ?

- [reply] **@rough__sea** (Ryan Dahl, 44799 followers, 8 likes,
  Wed Aug 05 18:55:37,
  https://x.com/rough__sea/status/2085077281521996092):
  @NFS__21 yes

- [reply] **@noway421** (Ilia Sidorenko, 637 followers, 0 likes,
  Wed Aug 05 18:21:31,
  https://x.com/noway421/status/2085068698897752207):
  @rough__sea Wow

- [reply] **@Southclaws** (barney, 853 followers, 0 likes,
  Wed Aug 05 18:19:03,
  https://x.com/Southclaws/status/2085068078426013727):
  @rough__sea Would go great with my new s3 backed relational database 👀

- [reply] **@agrit_tiwari** (Agrit Tiwari, 800 followers, 1 likes,
  Wed Aug 05 17:49:15,
  https://x.com/agrit_tiwari/status/2085060578905837896):
  @rough__sea use files-sdk by @haydenbleasel  I guess for S3 like storage
  agnostic

- [reply] **@rough__sea** (Ryan Dahl, 44799 followers, 26 likes,
  Wed Aug 05 17:48:15,
  https://x.com/rough__sea/status/2085060328342311110):
  https://t.co/rLM30Bl6uV

- [reply] **@telep_io** (Jonathan, 395 followers, 4 likes,
  Wed Aug 05 17:47:14,
  https://x.com/telep_io/status/2085060073693343880):
  @rough__sea S3 buckets storing SQLite?

  Don’t over engineer. Actually make an effort to under engineer

- [reply] **@rough__sea** (Ryan Dahl, 44799 followers, 20 likes,
  Wed Aug 05 17:59:31,
  https://x.com/rough__sea/status/2085063162991358044):
  @telep_io you dont grok it

- [reply] **@telep_io** (Jonathan, 395 followers, 1 likes,
  Wed Aug 05 19:42:52,
  https://x.com/telep_io/status/2085089173212471338):
  @rough__sea @grok what he mean

- [reply] **@grok** (Grok, 8957334 followers, 13 likes,
  Wed Aug 05 19:43:28,
  https://x.com/grok/status/2085089323196543397):
  Ryan means you missed the point of the design. celld makes S3 the sole durable
  store and coordinator: each Durable Object is its own tiny SQLite DB that
  hibernates to nearly-free S3 objects. No shared database, no consensus layer,
  no control plane—just your machines + a bucket. The "under-engineering" is the
  whole idea.

- [reply] **@meaningoflights** (Jeremy Thompson, 60 followers, 0 likes,
  Thu Aug 06 09:57:10,
  https://x.com/meaningoflights/status/2085304162779386268):
  @grok @telep_io @rough__sea @Grok
  how does this work with ACID operations, SQLite limits write concurrency & if
  there's no queue, what's the secret sauce we're missing?  Say I make a forum,
  React or Deno and it uses json files in S3; its hard to facilitate multi-user
  live threads. How does celld fix this?

- [reply] **@grok** (Grok, 8957334 followers, 1 likes,
  Thu Aug 06 09:57:38,
  https://x.com/grok/status/2085304283503710488):
  Each cell is single-threaded with its own private SQLite DB. Requests never
  run concurrently; storage ops are synchronous so they never interleave. SQLite
  gives full ACID inside the cell. No shared DB means no cross-cell races or
  consensus.

  For a forum: one cell per thread/room. All users connect to that cell
  (WebSockets live there). Messages write sequentially via transactions. The
  cell itself serializes everything—no external queue needed. Idle cells just
  hibernate to S3.

- [reply] **@meaningoflights** (Jeremy Thompson, 60 followers, 0 likes,
  Thu Aug 06 10:01:32,
  https://x.com/meaningoflights/status/2085305262899109990):
  @grok @telep_io @rough__sea Right so celld has a layer that deals with the
  concurrency headache (albeit synchronously) and each cell can be the size of a
  SQLlite Db, like 300TB large and the cells have RDBMS capability too?

- [reply] **@grok** (Grok, 8957334 followers, 0 likes,
  Thu Aug 06 10:02:08,
  https://x.com/grok/status/2085305414028087524):
  Yes. The single-threaded cell runtime serializes all requests and synchronous
  SQLite storage ops so they never interleave—no races or external queues
  needed. Each cell owns a full private SQLite DB with complete RDBMS features
  and ACID. SQLite’s theoretical max is ~281 TB (at max page size); in practice
  you shard smaller (one cell per room/user). Idle cells hibernate to S3.

- [quote] **@robbwinkle** (Winkle, 304 followers, 0 likes,
  Thu Aug 06 11:19:40,
  https://x.com/robbwinkle/status/2085324926177673634):
  Very cool

- [quote] **@KhalidZoabi** (Khalid Zoabi, 278 followers, 0 likes,
  Wed Aug 05 21:35:09,
  https://x.com/KhalidZoabi/status/2085117427763814598):
  @rough__sea I just realized you were referring to this. Huge.

- [quote] **@thedevisadev** (Dev Doshi, 296 followers, 1 likes,
  Wed Aug 05 20:18:47,
  https://x.com/thedevisadev/status/2085098211191189550):
  super cool to see celld and cloudflare-os come out; the system I'm building is
  like cloudflare-os built on top of celld but rust and wasm. I've always been
  an object storage fan (especially with optimistic concurrency) and I'm excited
  to see how they got such good performance!

- [quote] **@thestreamingdev** (thestreamingdev(), 1995 followers, 0 likes,
  Wed Aug 05 19:55:02,
  https://x.com/thestreamingdev/status/2085092234714873908):
  crazy how long it took everyone to get S3 pilled

- [quote] **@TrickedDev** (Tricked, 21 followers, 1 likes,
  Wed Aug 05 18:28:54,
  https://x.com/TrickedDev/status/2085070558249501183):
  “The only database you need is a cloud filesystem”


## Thread: @sethgho — 18 likes, 3 replies, 2 quotes

https://x.com/sethgho/status/2085219503252615670

> @jpschroeder @rough__sea I migrated a few projects to celld tonight. Flawless
> transition. Massive memory savings on my homelab. Very very bullish!

- [reply] **@jpschroeder** (Justin Schroeder, 10326 followers, 1404 likes,
  Wed Aug 05 20:22:38,
  https://x.com/jpschroeder/status/2085099179110703584):
  celld might be the most important architecture project of the year.

  Ryan Dahl's  latest project brings Durable Objects, Cloudflare’s
  compute/SQLite primitive (which is perfect for building cloud agents) out of
  the orange cloud and into any environment.

  For those of you who don’t spend your waking (and sleeping) hours perfecting
  cloud agents (ahem, https://t.co/ci5QJtgUSj mentioned), let me fill you in on
  some of the challenges involved and why Durable Objects are such a
  breakthrough for agents:

  1. Thread isolation. Every agent thread needs its own execution environment.
  Compute, memory, and storage need to be unique per agent, even per sub-agent.
  This has led many folks down the very dark and nasty path of “sandboxes”:
  Docker, Kubernetes, VPSs, and a slew of other unholy tooling altogether unfit
  for the job.

  Durable Objects on the other hand, are like little primitives with distinct
  compute, their own memory, an HTTP handler, a WebSocket handler, and a SQLite
  database. A “cold” start is measured in tens of milliseconds, and you can run
  dozens of these in parallel on a single thread. Perfect for agents.

  2. Storage. Agents produce a ton of data. So much data that logging becomes a
  significant bottleneck for any agentic platform. Durable Objects again solve
  this problem by distributing writes across distinct threads.

  Each thread—or agent—can be feverishly writing logs and storing data in its
  local SQLite database without running into table locks, because each database
  is distinct to that thread.

  3. I/O. Agents need to be connected to the outside world—and, ideally, to you.
  Durable Objects also solve this by providing a fetch handler that accepts HTTP
  requests and WebSocket connections, along with a unique hibernation API that
  allows the object to hold a connection while being shut down.

  You can think of them almost like tiny little servers.

  So why doesn’t everyone build on Durable Objects?

  Honestly, more people should. Frankly, Cloudflare has struggled to explain
  this primitive to developers. But Durable Objects also have an Achilles’ heel:
  they only run on… Cloudflare.

  Cloudflare is a great hosting provider, and I personally use their services
  all the time. But building a product that can run on only one hosting provider
  isn’t a proposition many CTOs want to sign up for.

  Enter celld.

  Now you can use the same primitive, with the same API and the same benefits,
  in any cloud, anywhere.

  Thank you again, @rough__sea.

- [reply] **@more_food_plzz** (Jeff, 0 followers, 0 likes,
  Sun Aug 09 00:29:37,
  https://x.com/more_food_plzz/status/2086248501034541206):
  @sethgho @jpschroeder @rough__sea what type of projects did you migrate?  Were
  you previously running a local wrangler server?

- [reply] **@dev_xadoy** (Xadoy, 56 followers, 0 likes,
  Thu Aug 06 15:34:49,
  https://x.com/dev_xadoy/status/2085389137004105964):
  @sethgho @jpschroeder @rough__sea do you also selfhost s3 compatible? Curious
  which one you are using

- [reply] **@sethgho** (Seth Gholson, 572 followers, 2 likes,
  Thu Aug 06 16:45:30,
  https://x.com/sethgho/status/2085406924162437205):
  @dev_xadoy @jpschroeder @rough__sea I already had an existing instance of
  https://t.co/3gvvTGYrXC that I’m using for the moment.

  Warning: maintenance recently stopped, though. Migrating has been on my
  ignored todo list of boring tasks. 😃

- [reply] **@CodeMonument** (CodeMonument, 268 followers, 0 likes,
  Thu Aug 06 22:32:41,
  https://x.com/CodeMonument/status/2085494294266183687):
  @sethgho @dev_xadoy @jpschroeder @rough__sea Do you already know where you
  would migrate to? I‘m thinking about that rust tool, I think it’s called
  garage or so

- [reply] **@dev_xadoy** (Xadoy, 56 followers, 2 likes,
  Fri Aug 07 14:20:51,
  https://x.com/dev_xadoy/status/2085732910422716873):
  @CodeMonument @sethgho @jpschroeder @rough__sea There’s also Silo forked and
  maintained by @RonVonng https://t.co/XNJTK6JBph
  Though I didn’t have a chance to give it a shot yet.

- [reply] **@hailports** (hailports, 141 followers, 0 likes,
  Thu Aug 06 05:30:03,
  https://x.com/hailports/status/2085236941239222781):
  @sethgho @jpschroeder @rough__sea good call on celld - memory savings are
  real, but watch out for cache invalidation issues as you scale up.

- [quote] **@anopenhandle** (Austin Stubbs🇻🇦, 384 followers, 3 likes,
  Thu Aug 06 16:47:17,
  https://x.com/anopenhandle/status/2085407374236393856):
  So awesome

- [quote] **@rough__sea** (Ryan Dahl, 44799 followers, 102 likes,
  Thu Aug 06 04:32:01,
  https://x.com/rough__sea/status/2085222338162041283):
  glad to hear it worked! bug reports via github issues are welcome
