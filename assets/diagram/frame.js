// Runs in a frame that has no origin, no network and nothing but this and mermaid. Text in, a drawing out.
const themes = {
  light: { bg: '#ffffff', ink: '#1d1a16', soft: '#6d6358', fill: '#fff1e4', line: '#b9aea2', accent: '#c43d07', note: '#ffefc4', group: '#fffaf5',
    series: ['#ffcdb8', '#cbdaff', '#bfe6d5', '#ddd2ff', '#ffe3a0', '#bfe3e6', '#f7c8d8', '#e6dbcf'] },
  dark: { bg: '#231f1b', ink: '#fffaf5', soft: '#a99e92', fill: '#332c26', line: '#6d6358', accent: '#ff8a5c', note: '#4a3b14', group: '#2a2521',
    series: ['#80381a', '#294a96', '#1b6345', '#51399b', '#6b520f', '#20606a', '#7a3450', '#544a40'] },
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
    sectionBkgColor: t.group, altSectionBkgColor: t.bg, sectionBkgColor2: t.group, excludeBkgColor: dark ? '#3b352f' : '#f0e5d9', gridColor: t.line,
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
