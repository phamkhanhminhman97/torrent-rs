// What a file is, told by its extension. Only picks an icon, nothing depends on it.

const KINDS = {
  video: "mkv mp4 avi mov webm m4v ts wmv mpg",
  audio: "flac mp3 m4a wav ogg opus aac ape aiff",
  image: "jpg jpeg png tif tiff gif webp heic svg raw psd",
  book: "pdf epub mobi txt doc docx odt azw3 djvu md cbz cbr",
  disc: "iso dmg img pkg exe msi apk deb rpm appimage",
  archive: "zip rar 7z tar gz xz bz2 zst tgz",
};
const byExtension = new Map(Object.entries(KINDS).flatMap(([kind, list]) => list.split(" ").map((one) => [one, kind])));

export const kindOf = (path) => byExtension.get(path?.split(".").at(-1).toLowerCase()) ?? "drop";
