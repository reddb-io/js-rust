// Recker's SEO rules count matches with `text.match(regex) || []` and read
// `.length` (and the elements) from the union of the match array and the
// empty fallback.
function countEmojis(text: string): number {
  const emojiRegex = /[\u{1F300}-\u{1F9FF}]|[\u{2600}-\u{26FF}]/gu;
  const emojis = text.match(emojiRegex) || [];
  if (emojis.length > 1) {
    console.log('many', emojis.length, emojis.join(''));
  }
  return emojis.length;
}
console.log(countEmojis('sun ☀ and rocket 🚀 and plant 🌱'), countEmojis('plain text'));
const words = 'alpha beta'.match(/\w+/g) || [];
console.log(words.length, words[1], words.map((word) => word.toUpperCase()).join('-'));
const none = 'abc'.match(/\d/g) || [];
console.log(none.length, JSON.stringify(none));

function contacts(text: string): string[] {
  const emailRegex = /[a-z]+@[a-z]+\.[a-z]+/g;
  return (text.match(emailRegex) || []).filter(e => !e.endsWith(".png") && !e.endsWith(".jpg") && !e.endsWith(".webp"));
}
console.log(contacts("hi@x.dev pic@x.png you@x.net").join(","));
console.log(contacts("nothing").length);
