// Offline WebView2 sample only. Measure vsync callbacks separately from draws.
// The native input surface, dashboard and real pointer are never driven here.
(() => {
  const face = document.getElementById('dragon-expression');
  const motion = document.getElementById('dragon-motion');
  const pet = document.getElementById('character');
  const clock = [], draws = [], faces = [], states = new Set();
  const proto = CanvasRenderingContext2D.prototype;
  const draw = proto.drawImage, put = proto.putImageData;
  const submit = list => {
    const stamp = document.timeline.currentTime;
    if (stamp != null && list.at(-1) !== stamp) list.push(stamp);
  };
  let composites = 0;
  proto.drawImage = function (...args) {
    if (this.canvas === face) { composites++; submit(faces); }
    return draw.apply(this,args);
  };
  proto.putImageData = function (...args) {
    if (this.canvas === motion) submit(draws);
    return put.apply(this,args);
  };
  const summarize = times => {
    const gaps = times.slice(1).map((t,i)=>t-times[i]).sort((a,b)=>a-b);
    return { frames:times.length, p95Ms:Math.round((gaps[Math.ceil(gaps.length*.95)-1] || 0)*10)/10,
      over50:gaps.filter(n=>n>50.1).length };
  };
  let start, hidden = false;
  function tick(time) {
    start ??= time;
    clock.push(time);
    hidden ||= document.hidden || !pet.offsetWidth;
    if (pet.dataset.expression) states.add(pet.dataset.expression);
    if (time - start < 40000) return requestAnimationFrame(tick);
    proto.drawImage = draw;
    proto.putImageData = put;
    const ok = !hidden && draws.length > 100 && faces.length > 20 &&
      ['heart','spiral-eyes','prayer'].every(name=>states.has(name));
    window.__TAURI__.core.invoke('check_view',{report:{ok, hidden, width:pet.offsetWidth,
      duration:Math.round(time-start), states:[...states], display:summarize(clock),
      motion:summarize(draws), faces:summarize(faces), composites}});
  }
  requestAnimationFrame(tick);
})();
