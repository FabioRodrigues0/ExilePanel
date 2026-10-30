export function renderPlaceholder(title, description, container) {
  container.innerHTML = `
    <div class="placeholder-module">
      <h2>${title}</h2>
      <p>${description}</p>
      <p><em>Em Construção — ver SPEC.md, Phase 2.</em></p>
    </div>
  `;
}
