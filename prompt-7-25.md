You're in the repo of a Svelte/Tauri task management app with Linux x64 and Android build targets. It operates by displaying views from the /src/routes folder. All of the tasks exist on disk at ~/syncthing/DayLight/Tasks.

I'm having a significant problem with the recurrence functions, which are available at /src/lib/services. Within the past couple of days, the app has stopped creating "new" instances of recurring tasks when existing entries have not been completed.

But regardless of that, you can use ~/syncthing/DayLight/Tasks/Jobs apply.md and ~/syncthing/DayLight/Tasks/Incog clear.md as examples of daily recurring tasks and ~/syncthing/DayLight/Tasks/Repo cleanup.md as an example of a task that *should* populate for today.

I need to understand why the active instances aren't closing (there should never be dozens of active instances for me to track time from older days, just one to three from days I haven't closed out in the app) and why new entries aren't being committed.