import { toast } from "sonner";
import { publishToStore, saveCreatorManifest, type CreatorWallpaper } from "@/types/tauri";

/**
 * Publish a Studio project to the Mural Store, from Studio or the Library.
 * Asks for an author name the first time a project has none and saves it in
 * the project; the author id is made once per install.
 */
export async function publishProject(project: CreatorWallpaper): Promise<void> {
  const title = project.manifest.title;
  let author = project.manifest.author.trim();
  if (!author) {
    author = (window.prompt(`Publish "${title}" under which author name?`) ?? "").trim();
    if (!author) return;
    try {
      await saveCreatorManifest(project.path, { ...project.manifest, author });
    } catch (err) {
      toast.error(`Could not save the author: ${err}`);
      return;
    }
  }
  let authorId = localStorage.getItem("mural.store.authorId");
  if (!authorId) {
    authorId = crypto.randomUUID();
    localStorage.setItem("mural.store.authorId", authorId);
  }
  toast.info(`Publishing "${title}"...`);
  try {
    const id = await publishToStore(project.path, author, authorId);
    toast.success(`Published "${title}" to the Mural Store (${id})`);
  } catch (err) {
    toast.error(`Publish failed: ${err}`);
  }
}
