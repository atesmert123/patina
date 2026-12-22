/* search bar and title controls */
function syncTitle() {
  $('t-icon').value = X().title.icon;
  $('t-gap').value = X().title.gap;
  $('t-text').checked = X().title.text !== false;
  $('cat-style').value = X().cs;
}
function wireSearchTitle() {
  [
    ['sb-style', 'style'],
    ['sb-shape', 'shape'],
    ['sb-size', 'size'],
  ].forEach(
    ([id, k]) =>
      ($(id).onchange = () => {
        X().sb[k] = $(id).value;
        paint(draft);
        liveSave();
      }),
  );
  [
    ['sb-width', 'width'],
    ['sb-opacity', 'opacity'],
  ].forEach(
    ([id, k]) =>
      ($(id).oninput = () => {
        X().sb[k] = Number($(id).value);
        paint(draft);
        liveSave();
      }),
  );
  $('autocorrect').onchange = () => {
    X().autocorrect = $('autocorrect').checked;
    showFix($('q').value);
    liveSave();
  };
  $('t-text').onchange = () => {
    X().title.text = $('t-text').checked;
    paint(draft);
    liveSave();
  };
  $('cat-style').onchange = () => {
    X().cs = $('cat-style').value;
    paint(draft);
    liveSave();
  };
  [
    ['t-icon', 'icon'],
    ['t-gap', 'gap'],
  ].forEach(
    ([id, k]) =>
      ($(id).oninput = () => {
        X().title[k] = Number($(id).value);
        paint(draft);
        liveSave();
      }),
  );
}
