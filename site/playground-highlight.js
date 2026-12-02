import { zeoTokenStyle } from "./zeo-token-style.mjs";

export async function enableHighlighting(input, layer) {
    const assets = "./playground-assets/";
    const [wasm, definition] = await Promise.all([
        fetch(assets + "onig.wasm").then(response => response.arrayBuffer()),
        fetch(assets + "zeo.tmLanguage.json").then(response => response.json()),
    ]);
    await window.onig.loadWASM(wasm);
    const registry = new window.vscodetextmate.Registry({
        onigLib: Promise.resolve(window.onig),
        loadGrammar: async () => definition,
    });
    const grammar = await registry.loadGrammar("source.zeo");

    function syncScroll() {
        layer.scrollTop = input.scrollTop;
        layer.scrollLeft = input.scrollLeft;
    }

    function render() {
        const content = document.createDocumentFragment();
        let state = window.vscodetextmate.INITIAL;
        for (const line of input.value.split("\n")) {
            const { tokens, ruleStack } = grammar.tokenizeLine(line, state);
            state = ruleStack;
            for (const token of tokens) {
                const text = line.slice(token.startIndex, token.endIndex);
                const style = zeoTokenStyle(token.scopes.at(-1));
                if (style) {
                    const span = document.createElement("span");
                    span.className = "tok-" + style;
                    span.textContent = text;
                    content.append(span);
                } else {
                    content.append(text);
                }
            }
            content.append("\n");
        }
        layer.replaceChildren(content);
        syncScroll();
    }

    input.addEventListener("input", render);
    input.addEventListener("scroll", syncScroll);
    new ResizeObserver(() => {
        layer.style.width = input.clientWidth + "px";
        layer.style.height = input.clientHeight + "px";
        syncScroll();
    }).observe(input);
    render();
    input.parentElement.classList.add("highlighted");
}
