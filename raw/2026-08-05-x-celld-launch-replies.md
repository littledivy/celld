<!--
source: https://x.com/rough__sea/status/2085001943693549887 (and its reply tree)
posted: 2026-08-05 13:56 UTC by Ryan Dahl (@rough__sea)
engagement at capture: 2,786 likes, 115 replies, 82 quotes on the root post
fetched: 2026-08-10 (twitterapi.io /twitter/tweet/replies/v2, paginated to
      exhaustion; 118 tweets total including the announcement and Ryan's own
      thread continuations and answers. Text verbatim, t.co links unresolved,
      wrapped at 80 columns. Order as returned: roughly newest first.)
why kept: primary record of X reception of the celld launch. Includes Ryan's
      design commentary (exact CF API, single tenancy, DST, litestream rust
      port) and the unanswered technical questions from launch week (lease
      expiry mid-request, failover write ordering, 90ms/20s numbers).
-->

# X replies: celld announcement (@rough__sea, 2026-08-05)

- **@rough__sea** (Ryan Dahl, 44782 followers,
  Wed Aug 05 13:56:15, 2786 likes,
  https://x.com/rough__sea/status/2085001943693549887):
  Introducing celld: a self-hosted, distributed Durable Objects and Workers
  implementation

  - celld = V8 + S3 + SQLite + LTX+ Tokio
  - programmed with exactly the Cloudflare Workers/DO JavaScript APIs and config
  - order of magnitude cheaper at scale
  - writes are durable before they're acknowledged, RPO=0
  - only depends on an S3 compatible bucket - no other infrastructure
  - ~4 MB memory per cell instance overhead
  - hibernated cells cost ~nothing, just their S3 storage
  - open source, Apache 2 licensed

- **@MrAhmadAwais** (Ahmad Awais, 52707 followers,
  Sat Aug 08 18:05:53, 0 likes,
  https://x.com/MrAhmadAwais/status/2086151931312128448):
  @rough__sea Excited to try it. Awesome work as always!!

- **@rusabuilds** (rusa, 359 followers,
  Sat Aug 08 12:09:04, 0 likes,
  https://x.com/rusabuilds/status/2086062135734681913):
  @rough__sea s3 plus sqlite makes the storage easy and the lease hard. a
  durable object is only durable if exactly one writer holds it, so the whole
  design lives in what happens when a lease expires while a request is still in
  flight.

- **@beenotung** (Beeno Tung, 27 followers,
  Sat Aug 08 10:43:23, 0 likes,
  https://x.com/beenotung/status/2086040569273549065):
  @rough__sea Sounds like erlang or unison with persistent

- **@enrub_en** (Rubén, 37 followers,
  Sat Aug 08 09:14:36, 1 likes,
  https://x.com/enrub_en/status/2086018225851035827):
  @rough__sea Pretty interesting, look at this @juanan

- **@par4ma** (param, 23 followers,
  Sat Aug 08 05:51:43, 0 likes,
  https://x.com/par4ma/status/2085967171738558631):
  @rough__sea https://t.co/wcfh1pM1S5 - celld version when ?

- **@Jeffrey47296149** (fryfry, 2 followers,
  Sat Aug 08 02:03:43, 0 likes,
  https://x.com/Jeffrey47296149/status/2085909794502926591):
  @rough__sea what are the implications of "Durable write latency being ~90ms"
  and failover being "~20s"?

  Also compared to cloudflare DO's, what are the tradeoffs of those two numbers?

- **@_prisis_** (Daniel, 433 followers,
  Fri Aug 07 23:37:08, 0 likes,
  https://x.com/_prisis_/status/2085872902209986878):
  @rough__sea did try to implement it https://t.co/jKxhQGjdhN, it does miss the
  sql layer :D, so i will wait a bit

- **@wgw_eth** (WGW ☂️ oss/acc, 4328 followers,
  Fri Aug 07 04:46:57, 0 likes,
  https://x.com/wgw_eth/status/2085588481992995261):
  @rough__sea how feasible ot is to use CF R2 as S3 for this? i mean.. why not 😅

- **@DriscollEllis** (ellis, 1338 followers,
  Fri Aug 07 04:20:26, 0 likes,
  https://x.com/DriscollEllis/status/2085581808758862051):
  @rough__sea amazing & timely

- **@stillpointlab** (Stillpoint Lab, 7 followers,
  Fri Aug 07 02:52:45, 0 likes,
  https://x.com/stillpointlab/status/2085559746237743353):
  @rough__sea I'm dumb and can't understand what this is used for. Does this
  replace a distributed db? or redis-like?

- **@matthiasgiger** (Matthias Giger, 153 followers,
  Thu Aug 06 22:19:35, 0 likes,
  https://x.com/matthiasgiger/status/2085490998843756951):
  @rough__sea Vercel needs something like this as well. Also, I'll switch to
  Deno if Bun never makes a release.

- **@TicAssociation** (TIC Association, 242 followers,
  Thu Aug 06 21:00:27, 0 likes,
  https://x.com/TicAssociation/status/2085471085395354066):
  @rough__sea Durable objects without the Cloudflare tax is a game changer for
  scaling automation.

- **@LifeLineLogics** (LifeLine, 779 followers,
  Thu Aug 06 18:49:25, 0 likes,
  https://x.com/LifeLineLogics/status/2085438108170879001):
  @rough__sea Can someone explain this to me like I am five years old?

- **@NoOp0x** (NoOperation, 35 followers,
  Thu Aug 06 18:29:16, 0 likes,
  https://x.com/NoOp0x/status/2085433039170028015):
  @rough__sea Does this solve the single thread thing with normal workers?

- **@AbdMuizAdeyemo** (Abdulmuiz Adeyemo, 2496 followers,
  Thu Aug 06 18:01:34, 0 likes,
  https://x.com/AbdMuizAdeyemo/status/2085426069323100202):
  @rough__sea This will be greatly useful

- **@alleneubank** (Allen, 1985 followers,
  Thu Aug 06 17:00:57, 0 likes,
  https://x.com/alleneubank/status/2085410811015536833):
  @rough__sea so fun, great example. worked flawlessly. epic work.

  https://t.co/q8NjdJOsqK
  https://t.co/9KMlKqC2Cc

- **@v1ctayo** (Victor Adetayo, 1 followers,
  Thu Aug 06 16:16:37, 0 likes,
  https://x.com/v1ctayo/status/2085399654984819160):
  @rough__sea I was just hoping for something like this!

- **@__dominikvit** (Dominik Vít, 220 followers,
  Thu Aug 06 14:36:58, 0 likes,
  https://x.com/__dominikvit/status/2085374578793054236):
  @rough__sea This is awesome! Does each app currently require a dedicated node
  or fleet of nodes? Are there plans to support multiple apps or environments,
  including per-PR environments, on a shared node?

- **@Chinoman10_** (Chinoman10, 1209 followers,
  Thu Aug 06 12:44:40, 0 likes,
  https://x.com/Chinoman10_/status/2085346317291622903):
  @rough__sea Wish it were Bun instead of V8's... But then that wouldn't be a
  1-to-1 to Cloudflare's...
  Glad this exists! There might come a time in the future where I need to
  self-host my DO's instead of keep using CF's, and I hope I get there, but
  that's not now 😅

- **@camale0nrar0** (Camaleón Raro, 26 followers,
  Thu Aug 06 11:46:02, 1 likes,
  https://x.com/camale0nrar0/status/2085331560945889661):
  @rough__sea celld solves the massive lock-in of cloudflare workers for
  local-first testing and cheap scale.
  we had to build a custom V8 sandbox runner just to test agentic worker loops
  offline without paying per execution.
  are you doing distributed replication across nodes?

- **@tebohocmolise** (Teboho Molise, 209 followers,
  Thu Aug 06 10:55:54, 0 likes,
  https://x.com/tebohocmolise/status/2085318946081669358):
  @rough__sea Interesting

- **@seclink** (Y11, 31473 followers,
  Thu Aug 06 10:15:23, 0 likes,
  https://x.com/seclink/status/2085308747765993767):
  @rough__sea @grok
  这个纯研究还是有工业意义，具体工业场景视角看意义是什么，有开源数据集或者开源项目代码吗？从多个数据源交叉验证，不要只看新闻媒体一面之辞。帮我排除没意义的垃圾商业营销推广、诈骗
  以及自吹自擂，自嗨，无病呻吟。

- **@evangineer** (Mamading Ceesay, 3152 followers,
  Thu Aug 06 07:56:52, 1 likes,
  https://x.com/evangineer/status/2085273889911849313):
  @rough__sea celld and RustFS, let's go!

- **@SreeramG** (Sreeram Garlapati, 6014 followers,
  Thu Aug 06 07:20:05, 0 likes,
  https://x.com/SreeramG/status/2085264632860770597):
  @rough__sea As cloud abstractions mature, expect more projects that separate
  the developer experience from the underlying provider.

- **@dctanner** (Damien C. Tanner, 5236 followers,
  Thu Aug 06 06:15:44, 0 likes,
  https://x.com/dctanner/status/2085248440506671518):
  @rough__sea Incredible. I hope we see more adoption of DOs now

- **@saurabhp75** (Saurabh Prakash, 42 followers,
  Thu Aug 06 05:48:42, 0 likes,
  https://x.com/saurabhp75/status/2085241634921607643):
  @rough__sea Not all slop is bad.

- **@doodlestein** (Jeffrey Emanuel, 47101 followers,
  Thu Aug 06 04:36:16, 8 likes,
  https://x.com/doodlestein/status/2085223407176606192):
  @rough__sea You should really consider replacing Tokio with asupersync to get
  cancel correctness:

   https://t.co/JnSBjnlw3M

- **@ruqqq** (ruqqq, 1214 followers,
  Thu Aug 06 04:03:08, 0 likes,
  https://x.com/ruqqq/status/2085215069957472514):
  @rough__sea Congrats on the work. Been waiting for something like this for a
  while.

  Quick Q: are the LTX only persisted to disk on idle? Wondering about the
  durability of a cell.

- **@nickmolnar** (Nick Molnar, 1135 followers,
  Thu Aug 06 03:29:09, 0 likes,
  https://x.com/nickmolnar/status/2085206517624836190):
  @rough__sea One nice thing is I assume we can raise some of the limits, like
  the 128MB memory ceiling, if we have workloads that need to do heavier
  lifting.

- **@lilienblum** (Dan, 227 followers,
  Thu Aug 06 03:11:26, 2 likes,
  https://x.com/lilienblum/status/2085202057427083611):
  @rough__sea Cool! What about consistency? DO provides strong consistent as far
  as I remember.

- **@TysonTrautmann** (Tyson Trautmann, 1397 followers,
  Thu Aug 06 03:04:04, 1 likes,
  https://x.com/TysonTrautmann/status/2085200205994152323):
  @rough__sea If you want to paint an accurate picture of TCO, it doesn't make
  sense to compare a managed service to a self-host framework.

- **@patrickgwsmith** (Patrick Smith, 1338 followers,
  Thu Aug 06 02:58:51, 0 likes,
  https://x.com/patrickgwsmith/status/2085198892887683365):
  @rough__sea i’ll wait for lldce

- **@GrigoryEvko** (Grigory Evko, 465 followers,
  Thu Aug 06 02:54:46, 2 likes,
  https://x.com/GrigoryEvko/status/2085197865274483145):
  @rough__sea Congrats! Do you know any S3 compatible thing without insance
  pricing? Without paying like HDD worth per month for storage and traffic like
  it's being delivered on usb flashes by delivery guys on bikes?

- **@rough__sea** (Ryan Dahl, 44782 followers,
  Thu Aug 06 03:22:30, 14 likes,
  https://x.com/rough__sea/status/2085204842650431807):
  @GrigoryEvko R2 is pretty nice

- **@tpozbl** (Sony AK, 265 followers,
  Thu Aug 06 01:38:18, 0 likes,
  https://x.com/tpozbl/status/2085178621443072426):
  @rough__sea for the project like this, and average user like me, I always
  curious about the use cases, , the potential is huge

- **@sebuzdugan** (Sebastian Buzdugan, 5874 followers,
  Thu Aug 06 01:30:08, 0 likes,
  https://x.com/sebuzdugan/status/2085176563599814862):
  @rough__sea durable writes do not guarantee write ordering during failover,
  which is the harder contract

- **@khanhicetea** (Khanh Nguyen, 53 followers,
  Thu Aug 06 01:15:56, 2 likes,
  https://x.com/khanhicetea/status/2085172991261130823):
  @rough__sea so good, they are over 9000 cells! https://t.co/3uDdZlUWBN

- **@sidelined_cap** (踏空 Sidelined Capital, 5412 followers,
  Thu Aug 06 01:13:28, 0 likes,
  https://x.com/sidelined_cap/status/2085172368838918288):
  @rough__sea “Exactly the Cloudflare APIs” is how a weekend benchmark quietly
  turns into a migration plan.

- **@longtilwrong** (Edward, 1155 followers,
  Thu Aug 06 01:11:40, 0 likes,
  https://x.com/longtilwrong/status/2085171915896029576):
  @rough__sea Does celld have the same memory limitations as Cloudflare Workers
  (128MB max?)

- **@han4wluc** (Luciano Hanyon Wu, 57 followers,
  Thu Aug 06 01:01:29, 0 likes,
  https://x.com/han4wluc/status/2085169355793539191):
  @rough__sea sounds amazing but still trying to understand this!

- **@angerman** (moritz ✨, 2446 followers,
  Wed Aug 05 23:41:15, 0 likes,
  https://x.com/angerman/status/2085149163889754443):
  @rough__sea @mishushakov So the fundamental assumption is $50/8gb node/mo

- **@danizord** (Danizord ⏩, 1197 followers,
  Wed Aug 05 23:12:57, 0 likes,
  https://x.com/danizord/status/2085142042133303724):
  @rough__sea pure gold! can't wait to test it

- **@austin_dudas** (a u s t i n, 300 followers,
  Wed Aug 05 23:09:12, 1 likes,
  https://x.com/austin_dudas/status/2085141099056951372):
  @rough__sea someone pls respond with your fable researched celld vs. cf
  workers & DO vs. @rivet_dev actors pls, so we don't all have to spend our
  tokens on it

- **@ivanacostarubio** (Ivan, 1363 followers,
  Wed Aug 05 23:06:40, 0 likes,
  https://x.com/ivanacostarubio/status/2085140462482989413):
  @rough__sea 👑 🫡

- **@farhanhelmycode** (Farhan Helmy, 3588 followers,
  Wed Aug 05 22:30:10, 1 likes,
  https://x.com/farhanhelmycode/status/2085131274373746707):
  @rough__sea @khairulnazran might love this one

- **@sudorw** (أحمدُ, 9598 followers,
  Wed Aug 05 20:58:31, 3 likes,
  https://x.com/sudorw/status/2085108209245704231):
  @rough__sea @amorfati What’s your thought on this !

  https://t.co/WSXBXLi8Ry

  i built durable engine that’s db agnostic, it can work persistently even in
  both backend & frontend

- **@JacobPetterle** (Jacob, 165 followers,
  Wed Aug 05 20:56:28, 0 likes,
  https://x.com/JacobPetterle/status/2085107696110600585):
  @rough__sea https://t.co/fS3Nk0d6Bn

- **@emadgnia** (Emad Ghorbaninia, 891 followers,
  Wed Aug 05 20:22:50, 0 likes,
  https://x.com/emadgnia/status/2085099229798686939):
  @rough__sea RPO=0 with only an S3 dependency is the part that matters. Most
  "self-hosted alternative" projects quietly need three other services to
  actually run in production. This one doesn't.

- **@chiubaca** (@chiubaca, 553 followers,
  Wed Aug 05 20:12:20, 0 likes,
  https://x.com/chiubaca/status/2085096586619539770):
  @rough__sea low-key huge

- **@emofranceschini** (EmoPorEmilio 🇺🇾, 596 followers,
  Wed Aug 05 19:57:49, 0 likes,
  https://x.com/emofranceschini/status/2085092936933318844):
  @rough__sea awesome project, will look into it

  only thing is I'm still not ready for the docs-for-ai-not-for-humans :(
  https://t.co/Raom7ozXNj

- **@raymondreaming** (raymondreamer, 350 followers,
  Wed Aug 05 19:55:30, 0 likes,
  https://x.com/raymondreaming/status/2085092352842981643):
  @rough__sea @grok gimme 10 use cases this unlocks

- **@irbull** (Ian Bull, 1665 followers,
  Wed Aug 05 19:43:27, 0 likes,
  https://x.com/irbull/status/2085089320248000593):
  @rough__sea Your cost graph would look a lot more impressive if you didn't use
  a logarithmic scale. At first glance, I thought you scaled the same as Durable
  Objects with a different starting value.

- **@manschutz** (manschutz, 243 followers,
  Wed Aug 05 19:10:06, 0 likes,
  https://x.com/manschutz/status/2085080927554990128):
  @rough__sea How does it handle distrubuted servers handling requests? Both
  initial startup server selection, and live-singleton routing

- **@tensor_ninja** (gianni, 45 followers,
  Wed Aug 05 18:59:18, 0 likes,
  https://x.com/tensor_ninja/status/2085078210283204903):
  @rough__sea This is sick

- **@smolyakoff** (Konstantin Smolyakov, 21 followers,
  Wed Aug 05 18:44:44, 0 likes,
  https://x.com/smolyakoff/status/2085074541378736632):
  @rough__sea Any chance the backing storage will be pluggable? Like using
  Postgres instead of S3?

- **@justisabelll** (*＊, 212 followers,
  Wed Aug 05 18:27:52, 0 likes,
  https://x.com/justisabelll/status/2085070297288376547):
  @rough__sea Man this is so cool

- **@WilcoKr** (Wilco Kruijer, 312 followers,
  Wed Aug 05 18:25:24, 0 likes,
  https://x.com/WilcoKr/status/2085069676007100826):
  @rough__sea Why doesn't this run on Deno? Is this planned?

- **@founder_sohan** (Founder Sohan — XReply, 1007 followers,
  Wed Aug 05 18:06:00, 0 likes,
  https://x.com/founder_sohan/status/2085064795745910900):
  @rough__sea This is the kind of architecture that makes you wonder why
  everyone else needs a control plane.

- **@PuterOnX** (Puter, 230 followers,
  Wed Aug 05 17:34:01, 2 likes,
  https://x.com/PuterOnX/status/2085056745903440230):
  @rough__sea Finally rivet actors alternative I was waiting for something like
  this from someone like you, good stuff

- **@raphaeltm_** (Raphaël T-M, 433 followers,
  Wed Aug 05 17:10:25, 1 likes,
  https://x.com/raphaeltm_/status/2085050806944809374):
  @rough__sea Epic!

- **@anopenhandle** (Austin Stubbs🇻🇦, 383 followers,
  Wed Aug 05 16:59:13, 0 likes,
  https://x.com/anopenhandle/status/2085047989035299030):
  @rough__sea Bravo

- **@sfich_** (Stanley Fich, 55 followers,
  Wed Aug 05 16:51:40, 0 likes,
  https://x.com/sfich_/status/2085046086969004156):
  @rough__sea @boristane Legendary.

- **@agrit_tiwari** (Agrit Tiwari, 799 followers,
  Wed Aug 05 16:51:26, 0 likes,
  https://x.com/agrit_tiwari/status/2085046030886920444):
  @rough__sea Woah. Durable execution is gonna be the core of almost every
  designed systems.
  Open source is gonna lead the way on the primitives launched by closed source
  in the AI economy.

- **@c7abe** (Gabe IP Packet Man, 237 followers,
  Wed Aug 05 16:51:03, 2 likes,
  https://x.com/c7abe/status/2085045934434738539):
  @rough__sea Impressive! Imma shove this in kubernetes so fast

- **@johnbakhmat** (John Bakhmat, 29 followers,
  Wed Aug 05 16:45:09, 0 likes,
  https://x.com/johnbakhmat/status/2085044448996577736):
  @rough__sea cc @dillon_mulroy thoughts?

- **@_prisis_** (Daniel, 433 followers,
  Wed Aug 05 16:45:07, 9 likes,
  https://x.com/_prisis_/status/2085044441887219880):
  @rough__sea Will give this a try for https://t.co/rHO7ixqQYI, looking for a
  way to add support for a different platform then Cloudflare, so I can host on
  different cloud providers.

- **@lukerramsden** (Luke Ramsden, 1183 followers,
  Wed Aug 05 16:42:47, 2 likes,
  https://x.com/lukerramsden/status/2085043853971620228):
  @rough__sea Holy shit

- **@Algorant** (Algorant, 74 followers,
  Wed Aug 05 16:40:26, 0 likes,
  https://x.com/Algorant/status/2085043261409038760):
  @rough__sea Whoa sick

- **@Cyb3ristic** (Cyberistic, 183 followers,
  Wed Aug 05 16:38:36, 0 likes,
  https://x.com/Cyb3ristic/status/2085042799833952748):
  @rough__sea wait this is sick

- **@setemiojo** (Olúwásetèmi, 4062 followers,
  Wed Aug 05 16:35:12, 0 likes,
  https://x.com/setemiojo/status/2085041946351841783):
  @rough__sea This seems interesting

- **@berzan** (berzan, 25281 followers,
  Wed Aug 05 16:33:16, 0 likes,
  https://x.com/berzan/status/2085041457833119882):
  @rough__sea wow 👀

- **@dwinity_eco** (Dwinity, 11377 followers,
  Wed Aug 05 16:32:54, 0 likes,
  https://x.com/dwinity_eco/status/2085041366006923429):
  @rough__sea the pricing already conceded the point. aws and google dropped
  egress fees in early 2024, but only if you leave completely, and the eu data
  act zeroes switching charges outright in january 2027. reimplementing the api
  is the easy half. the data is the part with gravity.

- **@zackangelo** (Zack Angelo, 706 followers,
  Wed Aug 05 16:22:27, 0 likes,
  https://x.com/zackangelo/status/2085038736442536336):
  @rough__sea looks very cool Ryan, cheers

- **@jurajmasar** (Juraj Masar, 1063 followers,
  Wed Aug 05 16:06:25, 0 likes,
  https://x.com/jurajmasar/status/2085034701392155011):
  @rough__sea Very cool!

- **@turadg** (⟨tuɾɑdʒ⟩, 777 followers,
  Wed Aug 05 15:58:05, 1 likes,
  https://x.com/turadg/status/2085032603795837240):
  @rough__sea Exemplary ack:

  The Durable Objects model … is one of the best primitives distributed systems
  has been handed in years, and that design is @KentonVarda and the Cloudflare
  Workers team's. celld is a love letter to their idea; a primitive this good
  deserves to run anywhere.

- **@jpschroeder** (Justin Schroeder, 10297 followers,
  Wed Aug 05 15:57:26, 3 likes,
  https://x.com/jpschroeder/status/2085032441996017870):
  @rough__sea omg omg omg omg. YES.

- **@rough__sea** (Ryan Dahl, 44782 followers,
  Wed Aug 05 15:57:00, 65 likes,
  https://x.com/rough__sea/status/2085032332889850364):
  The examples are unsurprising https://t.co/4mCgmBfmaS

  For a long time I knew how I wanted this system to be designed (resting
  entirely on compare-and-swap from object storage and litestream) but I was
  trying to design a Durable Objects-like but not quite exact API. I think we
  can all agree that DO's API isn't perfect.

  However, it's a massive simplification to not have slight impedance mismatches
  at the surface layer. Instead I've given in and implemented exactly
  Cloudflare's API - wranger.toml and all. This, along with the decision to
  focus on single tenancy, allowed me to get this shipped.

- **@Mrityu_n_jay1** (Mritunjay Rai, 13 followers,
  Wed Aug 05 15:53:12, 0 likes,
  https://x.com/Mrityu_n_jay1/status/2085031376429134158):
  @rough__sea This is good, but i think durable objects still win because of
  zero cost hibernation. Here we don't pay for v8 isolate's memory when
  hibernating but we are still paying for the memory to keep the websocket
  connections alive, but in DO this cost is 0.

- **@carllerche** (Carl Lerche, 6902 followers,
  Wed Aug 05 15:52:04, 7 likes,
  https://x.com/carllerche/status/2085031091946364995):
  @rough__sea That is awesome. Well done.

- **@devstein64** (Devin Stein, 662 followers,
  Wed Aug 05 15:51:55, 1 likes,
  https://x.com/devstein64/status/2085031052872142869):
  @rough__sea @jkomyno woah

- **@jonas** (Jonas Templestein, 8426 followers,
  Wed Aug 05 15:40:39, 15 likes,
  https://x.com/jonas/status/2085028218529062952):
  This looks amazing! Does it also do the clever input/output gating so you can
  have a synchronous sqlite write API as per this blog post?

  https://t.co/NNLPkQxV43

  And I don't suppose you'd be able to add something along the lines of durable
  object facets and dynamic worker loader...?

  I'd really like to run this on my home assistant raspberry pi

- **@rough__sea** (Ryan Dahl, 44782 followers,
  Wed Aug 05 17:39:56, 23 likes,
  https://x.com/rough__sea/status/2085058235271430455):
  @jonas yes it does - RPO=0

  celld does support code mode but not facets

  https://t.co/ISulmrnyUv

- **@ewhauser** (Eric Hauser, 457 followers,
  Wed Aug 05 15:35:45, 2 likes,
  https://x.com/ewhauser/status/2085026984183431217):
  @rough__sea Great stuff. Is the tradeoff of no control plane/distributed
  coordinator a higher latency for each request against the object? You either
  have to buffer SQLite and accept loss or have higher latency because S3 isn’t
  fast?

- **@barelyreaper** (reaper, 160 followers,
  Wed Aug 05 15:33:53, 0 likes,
  https://x.com/barelyreaper/status/2085026512361910555):
  @rough__sea Noice, i have a usecase but have to wait till I get done with the
  existing project i'm on

- **@Lon** (Lon(), 3384 followers,
  Wed Aug 05 15:32:09, 0 likes,
  https://x.com/Lon/status/2085026078423429593):
  @rough__sea 👏👏👏

- **@yungalgorithm** (yung algorithm, 7134 followers,
  Wed Aug 05 15:31:40, 0 likes,
  https://x.com/yungalgorithm/status/2085025955186356591):
  @rough__sea based alert 🚨🚨🚨

  can u tell us why you wanted to build this / what the impotus was?

- **@alexandretrotel** (Alexandre Trotel, 369 followers,
  Wed Aug 05 15:28:33, 0 likes,
  https://x.com/alexandretrotel/status/2085025172336128401):
  @rough__sea gonna love that

- **@final_const** (Shvm, 163 followers,
  Wed Aug 05 15:20:25, 0 likes,
  https://x.com/final_const/status/2085023126765830219):
  @rough__sea Damn !

- **@DrejToolwell** (DrejT, 47 followers,
  Wed Aug 05 15:12:09, 1 likes,
  https://x.com/DrejToolwell/status/2085021043060801538):
  @rough__sea Literally the final piece for stateful sandboxes opensource infra

- **@alire8za** (Alireza Najafi, 205 followers,
  Wed Aug 05 15:11:41, 1 likes,
  https://x.com/alire8za/status/2085020925263786231):
  @rough__sea How does this compare with what rivet actors do?

- **@tomhaerter** (Tom Härter, 2032 followers,
  Wed Aug 05 15:11:10, 13 likes,
  https://x.com/tomhaerter/status/2085020799006654862):
  @rough__sea sloppedislop we now have cloudflare durable objects at home baby

- **@alanslkwong** (Alan K, 405 followers,
  Wed Aug 05 15:07:09, 0 likes,
  https://x.com/alanslkwong/status/2085019786640347422):
  @rough__sea The reason to want this is rarely cost. The finance app I build
  has no bank linking and no analytics on the data, because those records cannot
  leave the machine. That constraint sets the architecture long before any
  pricing page does. This is the layer that makes it viable.

- **@Shyim97** (Shyim, 900 followers,
  Wed Aug 05 15:04:09, 0 likes,
  https://x.com/Shyim97/status/2085019032286060743):
  @rough__sea will be those functionality integrated into deno itself at some
  point or also deno deploy. Whats the broader idea vs deno

- **@Leandro29009166** (生き甲斐, 44 followers,
  Wed Aug 05 14:58:11, 0 likes,
  https://x.com/Leandro29009166/status/2085017528774853073):
  @rough__sea Should I sell my cloudflare stocks?

- **@Nipsuli** (Nipsuli, 89 followers,
  Wed Aug 05 14:51:30, 1 likes,
  https://x.com/Nipsuli/status/2085015849870491960):
  @rough__sea This is super cool! I think DO is one of the coolest cloud
  primitive there is and have used them heavily. Love this!

- **@levan** (Levan Kvirkvelia, 6366 followers,
  Wed Aug 05 14:50:09, 1 likes,
  https://x.com/levan/status/2085015509175583050):
  @rough__sea huge if true

- **@xuanwo** (Xuanwo, 15521 followers,
  Wed Aug 05 14:45:38, 7 likes,
  https://x.com/xuanwo/status/2085014369822536060):
  @rough__sea How about taking a look over @ApacheOpenDAL, so that we can extend
  the same power to ALL Storage!

  Will to contribute this change!

- **@Vercantez** (Miguel Salinas, 2577 followers,
  Wed Aug 05 14:44:53, 2 likes,
  https://x.com/Vercantez/status/2085014183247073400):
  @rough__sea @boristane This is huge!

- **@jibayarea** (ⓙⓘⓑⓞⓢⓢ, 100 followers,
  Wed Aug 05 14:44:48, 0 likes,
  https://x.com/jibayarea/status/2085014161398911205):
  @rough__sea that was missing indeed

- **@maylivesforever** (Evan, 197 followers,
  Wed Aug 05 14:44:45, 0 likes,
  https://x.com/maylivesforever/status/2085014148115828938):
  @rough__sea @boristane my G!

- **@sidpalas** (Sid Palas, 13316 followers,
  Wed Aug 05 14:41:54, 6 likes,
  https://x.com/sidpalas/status/2085013430109458829):
  @rough__sea @boristane @colemurray — this might let you deploy the open
  inspect control plane outside of CF with minimal changes!

  I may experiment with that to see how easy/hard it would be!

- **@devinv97** (Devin, 40 followers,
  Wed Aug 05 14:38:57, 0 likes,
  https://x.com/devinv97/status/2085012688116105464):
  @rough__sea World class. Such an inspiration man.

- **@hizachlynn** (Lynn, 429 followers,
  Wed Aug 05 14:30:28, 1 likes,
  https://x.com/hizachlynn/status/2085010553639252043):
  @rough__sea really impressive engineering

- **@Cephalization** (tony, 179 followers,
  Wed Aug 05 14:28:01, 3 likes,
  https://x.com/Cephalization/status/2085009939420914160):
  @rough__sea @boristane oh this is incredible, I have been waiting for
  something like this for years

- **@rough__sea** (Ryan Dahl, 44783 followers,
  Wed Aug 05 14:25:48, 195 likes,
  https://x.com/rough__sea/status/2085009378886005154):
  I told myself I would never write another JS runtime 😅

- **@khanhicetea** (Khanh Nguyen, 53 followers,
  Wed Aug 05 14:25:30, 11 likes,
  https://x.com/khanhicetea/status/2085009303367504321):
  @rough__sea Hugeeeee! Sqlite + LTX from Litestream v0.5 ?

- **@rough__sea** (Ryan Dahl, 44783 followers,
  Wed Aug 05 14:31:35, 5 likes,
  https://x.com/rough__sea/status/2085010836687634882):
  @khanhicetea yes

- **@zwhitchcox** (Hurricane Zane, 287 followers,
  Wed Aug 05 14:18:29, 0 likes,
  https://x.com/zwhitchcox/status/2085007540069220813):
  @rough__sea @grok what are durable objects

- **@tanlethanh_** (Tan Le, 46 followers,
  Wed Aug 05 14:15:10, 2 likes,
  https://x.com/tanlethanh_/status/2085006703419154457):
  @rough__sea This is what I need for my next project, around personal
  computing. Thanks, legend!

- **@kennetpostigo** (Kennet Postigo, 61 followers,
  Wed Aug 05 14:11:29, 4 likes,
  https://x.com/kennetpostigo/status/2085005778436423797):
  @rough__sea This is awesome! Pretty slick approach, how would you say this
  stacks up against something like litestream?

- **@rough__sea** (Ryan Dahl, 44783 followers,
  Wed Aug 05 14:17:03, 17 likes,
  https://x.com/rough__sea/status/2085007178424037557):
  @kennetpostigo this is built on litestream (well, a rust port of it so it can
  run inside the process)

- **@kennetpostigo** (Kennet Postigo, 61 followers,
  Wed Aug 05 14:34:40, 2 likes,
  https://x.com/kennetpostigo/status/2085011612923007290):
  @rough__sea Dope! Congrats on the release!

- **@alexeeps** (alex, 325 followers,
  Wed Aug 05 14:07:07, 1 likes,
  https://x.com/alexeeps/status/2085004679059059132):
  @rough__sea oh man this is fun

- **@rough__sea** (Ryan Dahl, 44783 followers,
  Wed Aug 05 14:03:23, 280 likes,
  https://x.com/rough__sea/status/2085003739770028428):
  I've been working on this on-and-off for over a year. But it wasn't until I
  got serious about Deterministic Simulation Testing that things fell into
  place. Fable and Sol helped enormously to work through difficult design and
  bugs.

- **@odas0r** (Guilherme Rosado, 59 followers,
  Wed Aug 05 14:01:57, 1 likes,
  https://x.com/odas0r/status/2085003379265200201):
  @rough__sea omg, this is so cool

- **@rough__sea** (Ryan Dahl, 44783 followers,
  Wed Aug 05 13:56:50, 226 likes,
  https://x.com/rough__sea/status/2085002089844125879):
  https://t.co/h6684D0UOm

- **@rough__sea** (Ryan Dahl, 44783 followers,
  Wed Aug 05 13:56:24, 129 likes,
  https://x.com/rough__sea/status/2085001983166136378):
  https://t.co/ZvABJdtwDK
