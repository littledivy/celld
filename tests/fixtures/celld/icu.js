// Reports what the runtime's ICU data can do: Unicode property-of-strings
// regexes and non-English locale tables exist only in a complete icudtl.dat.
export default {
  fetch() {
    let emoji;
    try {
      emoji = new RegExp("\\p{RGI_Emoji}", "v").test("👍🏽");
    } catch {
      emoji = false;
    }
    return Response.json({
      emoji,
      de: new Intl.NumberFormat("de-DE").format(1234.5),
      month: new Intl.DateTimeFormat("en-US", { month: "long" })
        .format(new Date(Date.UTC(2026, 0, 15))),
    });
  },
};
