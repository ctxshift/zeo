// The mark uses the same ten corners as zeo-mark.svg, projected onto tilted planes.
(() => {
  const art = document.querySelector('.art');
  const canvas = art.querySelector('canvas');
  const button = document.querySelector('.motion');
  const motion = matchMedia('(prefers-reduced-motion: reduce)');
  const corners = [[15,6], [59,6], [59,20], [26,45], [60,45], [49,58], [5,58], [5,44], [38,19], [4,19]];
  const vertices = [];

  function point([x,y], layer, rgb) {
    vertices.push(x, y, layer, (rgb >> 16) / 255, ((rgb >> 8) & 255) / 255, (rgb & 255) / 255);
  }

  function strip(a, b, layer, color, width) {
    const x = b[0] - a[0], y = b[1] - a[1];
    const half = width / (2 * Math.hypot(x,y));
    const shift = ([u,v], t) => [u - t*y, v + t*x];
    for (const [p,s] of [[a,1],[a,-1],[b,1],[b,1],[a,-1],[b,-1]]) {
      point(shift(p, half*s), layer, color);
    }
  }

  // The two signal paths share the 1000 × 720 view box with the static circuit traces.
  for (const [lane,offset] of [-54,0,54].entries()) {
    strip([-190,760+offset],[114,586+offset],-1-lane,0x60ffda,5);
    strip([114,586+offset],[176,586+offset],-1-lane,0x60ffda,5);
    strip([176,586+offset],[390,464+offset],-1-lane,0x60ffda,5);
  }
  for (const [lane,offset] of [-68,0,68].entries()) {
    strip([552,356+offset],[804,212+offset],-4-lane,0xffbc77,5);
    strip([804,212+offset],[862,212+offset],-4-lane,0xffbc77,5);
    strip([862,212+offset],[1226,4+offset],-4-lane,0xffbc77,5);
  }

  const rim = [0xffbd89,0xff8e46,0xec6932,0x43edc4,0x417a6d,0x3a655e,0x34524d];
  const faces = [[9,0,1,9,1,8], [8,1,2,8,2,3,8,3,7,7,3,6], [3,4,5,3,5,6]];
  const copper = [0xffa568,0xff7337,0xad441f];
  for (let layer = 6; layer >= 0; layer--) {
    if (!layer) {
      // Extruded walls of the copper face. The other sheets are thin circuit outlines.
      corners.forEach((a,i) => {
        const b = corners[(i+1)%corners.length];
        for (const [p,z] of [[a,0],[a,.65],[b,0],[b,0],[a,.65],[b,.65]]) {
          point(p,z,0xa84621);
        }
      });
    }
    faces.forEach((indices, face) => {
      for (const i of indices) point(corners[i],layer,layer ? 0x161a1e : copper[face]);
    });
    corners.forEach((a,i) => {
      strip(a, corners[(i+1)%corners.length], layer, rim[layer], layer === 3 ? .36 : .2);
    });
  }
  strip(corners[8],corners[1],0,0xffcb92,.18);
  strip(corners[3],corners[6],0,0xffbb86,.18);

  const vertex = `
    attribute vec3 position;
    attribute vec3 pigment;
    uniform float time;
    uniform vec2 tilt;
    varying vec3 color;
    varying vec3 local;
    varying vec3 animation;

    void main() {
      color = pigment;
      local = position;
      animation = vec3(fract(.36*time), fract(time/7.), sin(2.*time-position.z));
      vec2 p = position.xy;
      float sheet = position.z;
      if (sheet >= 0.) {
        // An oblique projection keeps the silhouette readable as the layers separate.
        float phase = time * 1.12;
        float spread = 1. + .095 * sin(phase - .2 * sheet) + .05 * length(tilt);
        float depth = sheet * spread - 3.;
        vec2 q = (p - 32.) * vec2(9.25, 8.35);
        float yaw = .052 * sin(phase * .61) + .11 * tilt.x;
        float pitch = .04 * cos(phase * .72) + .09 * tilt.y;
        vec3 v = vec3(q, depth * 30.);
        v.xz = mat2(cos(yaw),sin(yaw),-sin(yaw),cos(yaw)) * v.xz;
        v.yz = mat2(cos(pitch),sin(pitch),-sin(pitch),cos(pitch)) * v.yz;
        p = v.xy + vec2(-.49 * v.z, -.1816 * v.x + .643 * v.z);
        p = .97 * p + vec2(503.,357. + 6. * sin(phase));
      }
      gl_Position = vec4(p / vec2(500.,-360.) + vec2(-1.,1.), 0., 1.);
    }
  `;
  const fragment = `
    precision mediump float;
    varying vec3 color;
    varying vec3 local;
    varying vec3 animation;

    void main() {
      vec3 rgb = color;
      float z = local.z;
      if (z < 0.) {
        float trail = fract(animation.x - local.x/490. + .318*z);
        if (trail > .16) discard;
        float pulse = 1. - smoothstep(0., .16, trail);
        gl_FragColor = vec4(mix(rgb,vec3(1.),pulse*.68),pulse);
        return;
      }
      float x = local.x/64.;
      float y = local.y/64.;
      float light = x + .28*y;
      float sweep = 2.8*animation.y - .75;
      float glint = 1. - smoothstep(0.,.19,abs(light-sweep));
      if (z < 1.) {
        if (z > 0.) {
          rgb *= .68 + .55*abs(cos(6.*light));
          rgb += vec3(.26,.11,.03)*pow(abs(sin(13.*light)),8.);
        } else {
          rgb += vec3(.12,.2,.14)*(.54-y);
        }
        rgb += glint*vec3(.12,.14,.1);
      } else {
        rgb *= 1. + .1*animation.z + .25*glint;
      }
      gl_FragColor = vec4(rgb,1.);
    }
  `;

  function renderer(gl) {
    const program = gl.createProgram();
    function attach(kind, source) {
      const shader = gl.createShader(kind);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
      gl.deleteShader(shader);
    }
    attach(gl.VERTEX_SHADER, vertex);
    attach(gl.FRAGMENT_SHADER, fragment);
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return null;
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(vertices), gl.STATIC_DRAW);
    for (const [attribute, offset] of [['position',0], ['pigment',12]]) {
      const location = gl.getAttribLocation(program, attribute);
      gl.enableVertexAttribArray(location);
      gl.vertexAttribPointer(location, 3, gl.FLOAT, false, 24, offset);
    }
    const clock = gl.getUniformLocation(program,'time');
    const tilt = gl.getUniformLocation(program,'tilt');
    gl.enable(gl.BLEND);
    gl.blendFuncSeparate(gl.SRC_ALPHA,gl.ONE_MINUS_SRC_ALPHA,gl.ONE,gl.ONE_MINUS_SRC_ALPHA);
    return (seconds, x, y) => {
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.uniform1f(clock, seconds);
      gl.uniform2f(tilt, x, y);
      gl.drawArrays(gl.TRIANGLES,0,vertices.length/6);
    };
  }

  let gl, draw, frame, last;
  let seconds = 0, x = 0, y = 0, targetX = 0, targetY = 0;
  let visible = false, paused = false;
  function resize() {
    if (!draw) return;
    const resolution = Math.min(2, devicePixelRatio);
    canvas.width = Math.round(art.clientWidth * resolution);
    canvas.height = Math.round(art.clientHeight * resolution);
    gl.viewport(0,0,canvas.width,canvas.height);
    draw(seconds,x,y);
  }
  function animate(now) {
    const dt = Math.max(0, Math.min((now-last)/1000,.05));
    last = now;
    seconds += dt;
    x += (targetX-x) * dt * 5;
    y += (targetY-y) * dt * 5;
    draw(seconds,x,y);
    frame = requestAnimationFrame(animate);
  }
  function update() {
    cancelAnimationFrame(frame);
    if (!motion.matches && visible && !document.hidden && !draw) {
      gl = canvas.getContext('webgl', {antialias:true, depth:false, powerPreference:'low-power'});
      if (gl && !gl.isContextLost()) draw = renderer(gl);
      resize();
    }
    const live = !motion.matches && !!draw;
    art.classList.toggle('live',live);
    button.hidden = !live;
    if (live && !paused && visible && !document.hidden) {
      last = performance.now();
      frame = requestAnimationFrame(animate);
    }
  }
  button.addEventListener('click', () => {
    paused = !paused;
    button.classList.toggle('paused',paused);
    button.setAttribute('aria-label',paused ? 'Play animation' : 'Pause animation');
    update();
  });
  art.parentElement.addEventListener('pointermove', event => {
    if (event.pointerType === 'touch' || !draw || paused || motion.matches) return;
    const rect = art.getBoundingClientRect();
    targetX = Math.max(-1, Math.min(1, (event.clientX-rect.left)*2/rect.width-1));
    targetY = Math.max(-1, Math.min(1, (event.clientY-rect.top)*2/rect.height-1));
  });
  art.parentElement.addEventListener('pointerleave', () => { targetX = targetY = 0; });
  canvas.addEventListener('webglcontextlost', event => {
    event.preventDefault();
    draw = null;
    update();
  });
  canvas.addEventListener('webglcontextrestored',update);
  motion.addEventListener('change',update);
  document.addEventListener('visibilitychange',update);
  new ResizeObserver(resize).observe(art);
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    update();
  }).observe(art);
})();
