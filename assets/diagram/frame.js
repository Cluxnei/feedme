// Runs in a frame that has no origin, no network and nothing but this and mermaid. Text in, a drawing out.
const themes = {
  light: { bg: '#ffffff', ink: '#23221e', soft: '#6b685f', fill: '#f6f2ea', line: '#b9b4a6', accent: '#b8450f', note: '#fdf3d3', group: '#faf9f6',
    series: ['#f2c9b0', '#bfd9ef', '#c9e3c2', '#dccdf0', '#f3dfa4', '#c4e4e0', '#f0c6d6', '#d9d5c9'] },
  dark: { bg: '#1f1f1c', ink: '#eceae3', soft: '#a09c90', fill: '#2d2c28', line: '#66635a', accent: '#ff9a5c', note: '#453c1e', group: '#262622',
    series: ['#7a4326', '#2f5476', '#3b6238', '#574478', '#6d5a1f', '#2c605b', '#70394e', '#4f4c43'] },
};

function variables(dark) {
  const t = themes[dark ? 'dark' : 'light'];
  const more = {};
  t.series.forEach((color, i) => {
    Object.assign(more, { [`cScale${i}`]: color, [`cScaleLabel${i}`]: t.ink, [`cScalePeer${i}`]: t.line, [`cScaleInv${i}`]: t.line,
      [`pie${i + 1}`]: color, [`git${i}`]: dark ? t.series[i] : color, [`gitBranchLabel${i}`]: t.ink, [`gitInv${i}`]: t.accent,
      [`fillType${i}`]: color });
  });
  for (let i = 8; i < 12; i++) Object.assign(more, { [`cScale${i}`]: t.series[i - 8], [`cScaleLabel${i}`]: t.ink, [`pie${i + 1}`]: t.series[i - 8] });
  return {
    darkMode: dark, background: t.bg, fontFamily: 'system-ui, sans-serif', fontSize: '14px',
    primaryColor: t.fill, primaryTextColor: t.ink, primaryBorderColor: t.line, secondaryColor: t.group, tertiaryColor: t.group,
    secondaryTextColor: t.ink, tertiaryTextColor: t.ink, lineColor: t.soft, textColor: t.ink, titleColor: t.ink, nodeTextColor: t.ink,
    clusterBkg: t.group, clusterBorder: t.line, edgeLabelBackground: t.bg,
    noteBkgColor: t.note, noteTextColor: t.ink, noteBorderColor: t.line,
    actorBkg: t.fill, actorBorder: t.line, actorTextColor: t.ink, actorLineColor: t.line, signalColor: t.soft, signalTextColor: t.ink,
    labelBoxBkgColor: t.fill, labelBoxBorderColor: t.line, labelTextColor: t.ink, loopTextColor: t.ink,
    activationBkgColor: t.series[7], activationBorderColor: t.line, sequenceNumberColor: t.bg,
    sectionBkgColor: t.group, altSectionBkgColor: t.bg, sectionBkgColor2: t.group, excludeBkgColor: dark ? '#33322d' : '#eceae3', gridColor: t.line,
    taskBkgColor: t.series[1], taskBorderColor: t.line, taskTextColor: t.ink, taskTextLightColor: t.ink, taskTextDarkColor: t.ink, taskTextOutsideColor: t.ink,
    activeTaskBkgColor: t.series[4], activeTaskBorderColor: t.accent, doneTaskBkgColor: t.series[7], doneTaskBorderColor: t.line,
    critBkgColor: t.series[0], critBorderColor: t.accent, todayLineColor: t.accent,
    pieTitleTextColor: t.ink, pieSectionTextColor: t.ink, pieLegendTextColor: t.ink, pieStrokeColor: t.bg, pieOuterStrokeColor: t.line, pieOpacity: '1',
    commitLabelColor: t.ink, commitLabelBackground: t.group, tagLabelColor: t.ink, tagLabelBackground: t.fill, tagLabelBorder: t.line,
    attributeBackgroundColorOdd: t.bg, attributeBackgroundColorEven: t.group, rowOdd: t.bg, rowEven: t.group,
    personBorder: t.line, personBkg: t.series[1], classText: t.ink, labelColor: t.ink, altBackground: t.group,
    ...more,
  };
}

addEventListener('message', async ({ source, data: { id, text, dark } }) => {
  if (source !== parent) return;
  let answer;
  try {
    mermaid.initialize({
      startOnLoad: false, securityLevel: 'strict', suppressErrorRendering: true, htmlLabels: false, flowchart: { htmlLabels: false },
      maxTextSize: 20000, maxEdges: 1000, theme: 'base', themeVariables: variables(dark),
    });
    const { svg } = await mermaid.render('d', text);
    const drawn = new DOMParser().parseFromString(svg, 'text/html').querySelector('svg');
    const [, , width, height] = drawn.getAttribute('viewBox').split(/[ ,]+/).map(Number);
    answer = { svg, width, height };
  } catch (error) {
    document.querySelectorAll('body > :not(script)').forEach((left) => left.remove());
    answer = { error: String(error?.message ?? error).split('\n')[0] };
  }
  parent.postMessage({ id, ...answer }, '*');
});
parent.postMessage({ id: 0 }, '*');
