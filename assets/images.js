// Images pasted or dropped on the comment form join the ones chosen in its field. live.js brings it with the form.
const field = document.querySelector('.comment-form [type="file"]');
const { form } = field;
const check = () => {
  const sizes = [...field.files].map((file) => file.size);
  const max = Number(field.dataset.max);
  const fits = sizes.every((size) => size <= max) && sizes.reduce((a, b) => a + b, 0) <= 4 * max;
  field.setCustomValidity(fits ? '' : field.dataset.tooLarge);
  form.elements.body.required = !sizes.length;
};
const take = (event, data) => {
  const images = [...data.files].filter((file) => file.type && field.accept.includes(file.type));
  if (!images.length) return;
  event.preventDefault();
  const all = new DataTransfer();
  for (const file of [...field.files, ...images]) all.items.add(file);
  field.files = all.files;
  check();
};
// Text from an office program brings a picture of itself.
form.addEventListener('paste', (event) => {
  if (!event.clipboardData.types.includes('text/plain')) take(event, event.clipboardData);
});
// Beside the form, the browser would open the file.
document.addEventListener('dragover', (event) => {
  if (event.dataTransfer.types.includes('Files')) event.preventDefault();
});
document.addEventListener('drop', (event) => {
  if (!event.dataTransfer.files.length) return;
  event.preventDefault();
  if (form.contains(event.target)) take(event, event.dataTransfer);
});
field.addEventListener('change', check);
check(); // The browser may have kept the files of a page that was left and come back to.
