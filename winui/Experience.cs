using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.Storage.Pickers;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly List<(ScrollViewer Body, StackPanel Status, ProgressBar Bar, TextBlock Stage, Button Cancel)> recipePages = [];
    private readonly List<string> inputs = [];
    private readonly ListView inputList = new() { Height = 290 };
    private readonly TextBox inputFilter = new() { PlaceholderText = "Filter names and paths" };
    private readonly TextBlock inputCount = Text("");
    private readonly TextBlock selectedFile = Text("");
    private readonly TextBlock recipeInfo = Text("");
    private readonly TextBlock fileLocation = Text("Choose a parent folder before creating copies.");
    private readonly TextBlock reviewLocation = Text("Choose a parent folder before creating copies.");
    private int[] shownInputs = [];
    private string destination = "";
    private bool recipeBusy, initialized, canCancel;

    private static TextBlock Text(string value) => new()
    {
        Text = value, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true,
        VerticalAlignment = VerticalAlignment.Center
    };

    private static TextBlock Hint(string value)
    {
        var label = Caption(value);
        label.TextWrapping = TextWrapping.Wrap;
        return label;
    }

    private static StackPanel Stack(params FrameworkElement[] items)
    {
        var panel = new StackPanel { Spacing = 9 };
        foreach (var item in items) panel.Children.Add(item);
        return panel;
    }

    private static StackPanel Toolbar(params FrameworkElement[] items)
    {
        var panel = Stack(items);
        panel.Orientation = Orientation.Horizontal;
        return panel;
    }

    private static Grid Pair(FrameworkElement left, FrameworkElement right, bool equal = false)
    {
        var grid = new Grid { ColumnSpacing = 12, RowSpacing = 12 };
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = equal ? new GridLength(1, GridUnitType.Star) : GridLength.Auto });
        Grid.SetColumn(right, 1);
        grid.Children.Add(left);
        grid.Children.Add(right);
        return grid;
    }

    private static Grid Panes(FrameworkElement left, FrameworkElement right)
    {
        var grid = Pair(left, right, true);
        grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        grid.SizeChanged += (_, e) =>
        {
            bool wide = e.NewSize.Width >= 750;
            Grid.SetRow(right, wide ? 0 : 1);
            Grid.SetColumn(right, wide ? 1 : 0);
            Grid.SetColumnSpan(left, wide ? 1 : 2);
            Grid.SetColumnSpan(right, wide ? 1 : 2);
        };
        return grid;
    }

    private static ListViewItem RecipeRow(string title, string detail)
    {
        var item = new ListViewItem
        {
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
            Content = new StackPanel { Children = { Label(title), Caption(detail) } }
        };
        AutomationProperties.SetName(item, $"{title}. {detail}");
        ToolTipService.SetToolTip(item, $"{title}\n{detail}");
        return item;
    }

    private static string Value(JsonElement obj, string key) => obj.GetProperty(key).GetString() ?? "";
    private static string[] Strings(JsonElement array) => array.EnumerateArray().Select(item => item.GetString() ?? "").ToArray();
    private static JsonObject ObjectValue(JsonElement item) => JsonNode.Parse(item.GetRawText())?.AsObject()
        ?? throw new InvalidOperationException("This recipe could not be read.");

    private Button Local(string label, Action work) => ActionButton(label, () => { work(); return Task.CompletedTask; });
    private Button PreviewButton() => ActionButton("Preview", PreviewRecipe, true);

    private Grid RecipePage(params FrameworkElement[] items)
    {
        var scroll = new ScrollViewer { Content = Stack(items), HorizontalScrollMode = ScrollMode.Disabled };
        var stage = Caption("");
        stage.VerticalAlignment = VerticalAlignment.Center;
        var bar = new ProgressBar { Minimum = 0, Maximum = 1 };
        var cancel = ActionButton("Cancel", CancelRecipeJob);
        var status = Stack(Pair(stage, cancel), bar);
        status.Visibility = Visibility.Collapsed;
        recipePages.Add((scroll, status, bar, stage, cancel));
        var page = new Grid { RowSpacing = 8 };
        page.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        page.RowDefinitions.Add(new RowDefinition());
        Grid.SetRow(scroll, 1);
        page.Children.Add(status);
        page.Children.Add(scroll);
        return page;
    }

    private async Task RecipeTask(string title, Func<Task> work)
    {
        if (recipeBusy) return;
        recipeBusy = true;
        try
        {
            foreach (var page in recipePages)
            {
                page.Body.IsEnabled = false;
                page.Status.Visibility = Visibility.Visible;
                page.Stage.Text = title;
                page.Bar.IsIndeterminate = true;
                page.Cancel.Visibility = Visibility.Collapsed;
            }
            await work();
        }
        finally
        {
            recipeBusy = false;
            foreach (var page in recipePages)
            {
                page.Body.IsEnabled = true;
                page.Bar.IsIndeterminate = false;
                page.Status.Visibility = Visibility.Collapsed;
            }
        }
    }

    private async Task<JsonElement> RunJob(object request)
    {
        await CallAsync(request);
        canCancel = true;
        foreach (var page in recipePages) page.Cancel.Visibility = Visibility.Visible;
        try
        {
            while (true)
            {
                var result = await CallAsync(new { op = "status" });
                if (!result.GetProperty("running").GetBoolean()) return result;
                var total = result.GetProperty("total").GetInt32();
                var done = result.GetProperty("done").GetInt32();
                var partial = result.GetProperty("partial").GetDouble();
                if (total > 0)
                {
                    foreach (var page in recipePages)
                    {
                        page.Bar.IsIndeterminate = false;
                        page.Bar.Value = Math.Clamp((done + partial) / total, 0, 1);
                        page.Stage.Text = $"{done + 1:N0} of {total:N0}  ·  {Value(result, "stage")}  ·  {Value(result, "subject")}";
                    }
                }
                await Task.Delay(150);
            }
        }
        finally
        {
            canCancel = false;
            foreach (var page in recipePages) page.Cancel.Visibility = Visibility.Collapsed;
        }
    }

    private void BuildPages()
    {
        ReceivePathsAsync = ReviewRecipeInputs;
        CanClosePreviewAsync = async () =>
        {
            if (recipeBusy) { Notify("Wait for the task to finish or cancel it before closing."); return false; }
            if (!await CanReplace(true)) return false;
            return inputs.Count == 0 || await ConfirmAsync("Close Recipes?", $"The {inputs.Count:N0} queued paths are not saved. Originals and completed results will stay on disk.", "Close");
        };
        AddPage("Builder", "\uE943", BuilderPage(), StartRecipes);
        AddPage("Files", "\uE8B7", FilesPage());
        AddPage("Review", "\uE890", ReviewPage());
        AddPage("Results", "\uE73E", ResultsPage());
        AddPage("Library", "\uE8F1", LibraryPage(), () => LoadLibrary(false));
        AddPage("Guide", "\uE82D", RecipeGuide());
        RegisterRecipeCommands();
        RefreshFiles();
    }

    private Task<bool> CanReplace(bool recipe)
    {
        if (!(recipe && DirtyRecipe) && !editedReview && !pendingFields) return Task.FromResult(true);
        var what = recipe && DirtyRecipe ? "Unsaved recipe changes" : "Review choices and invoice corrections";
        if (recipe && DirtyRecipe && (editedReview || pendingFields)) what += " and review edits";
        return ConfirmAsync("Discard unsaved changes?", $"{what} will be lost. Completed copies will not be removed.", "Discard");
    }

    private Task StartRecipes() => initialized ? Task.CompletedTask : RecipeTask("Loading recipe templates…", async () =>
    {
        var data = await CallAsync(new { op = "startup" });
        templates = data.GetProperty("templates").EnumerateArray().ToArray();
        blank = data.GetProperty("blank");
        tokens = Strings(data.GetProperty("tokens"));
        choices.Items.Clear();
        foreach (string label in Strings(data.GetProperty("choices"))) choices.Items.Add(new ComboBoxItem { Content = label });
        choices.SelectedIndex = 0;
        tools = data.GetProperty("tools").EnumerateArray().ToArray();
        handoffTool.ItemsSource = tools.Select(item => Value(item, "name")).ToArray();
        handoffTool.SelectedIndex = 0;
        BuildTemplates();
        await OpenRecipe(templates[0], false);
        initialized = true;
    });

    private Grid FilesPage()
    {
        AutomationProperties.SetName(inputFilter, "Filter the input queue");
        AutomationProperties.SetName(inputList, "Inputs in processing order");
        inputFilter.TextChanged += (_, _) =>
            RefreshFiles(inputList.SelectedIndex >= 0 ? shownInputs[inputList.SelectedIndex] : 0);
        inputList.SelectionChanged += (_, _) =>
        {
            selectedFile.Text = inputList.SelectedIndex < 0 ? "" : inputs[shownInputs[inputList.SelectedIndex]];
        };
        inputList.KeyDown += async (_, args) =>
        {
            if (args.Key != Windows.System.VirtualKey.Delete || recipeBusy) return;
            args.Handled = true;
            await GuardAsync(() => MoveFile(0));
        };
        return RecipePage(
            Card(Stack(Pair(recipeInfo, PreviewButton()), Hint("Preview performs all file processing in memory. Your originals are never modified."))),
            Card(Stack(Pair(Heading("Input order"), Toolbar(ActionButton("Add files", PickFiles, true), ActionButton("Add folders", PickFolder))),
                Hint("Choose or drop up to 256 local files, 128 MiB each and 2 GiB total. Folders add top-level files in name order."),
                Hint("Still JPEG, PNG, BMP, WebP · PDF · TXT, CSV, MD, LOG · DOCX, PPTX, XLSX · ZIP. Import a recipe JSON file separately."),
                Pair(inputFilter, Local("Reset", () => inputFilter.Text = "")), inputCount, inputList, selectedFile,
                Toolbar(ActionButton("Up", () => MoveFile(-1)), ActionButton("Down", () => MoveFile(1)),
                    ActionButton("Remove", () => MoveFile(0)), ActionButton("Clear queue", ClearFiles), ActionButton("Show in folder", RevealInput)))),
            Card(Stack(Heading("Results location"), Pair(fileLocation, ActionButton("Choose parent", ChooseDestination)))));
    }

    private Task PickFiles() => RecipeTask("Choose input files…", async () =>
    {
        var picker = new FileOpenPicker();
        WinRT.Interop.InitializeWithWindow.Initialize(picker, Hwnd);
        picker.FileTypeFilter.Add("*");
        var files = await picker.PickMultipleFilesAsync();
        if (files.Count > 0) await StagePaths(files.Select(file => file.Path).ToArray());
    });

    private Task PickFolder() => RecipeTask("Choose folders…", async () =>
    {
        var picker = new Microsoft.Windows.Storage.Pickers.FolderPicker(AppWindow.Id);
        var folders = await picker.PickMultipleFoldersAsync();
        if (folders.Count > 0) await Collect(folders.Select(folder => folder.Path).ToArray());
    });

    private Task ReviewRecipeInputs(string[] paths)
    {
        if (recipeBusy || !initialized) throw new InvalidOperationException("Finish the current task before adding files.");
        return RecipeTask("Checking local inputs…", () => StagePaths(paths));
    }

    private Task StagePaths(string[] paths) =>
        paths.Length == 1 && Path.GetExtension(paths[0]).Equals(".json", StringComparison.OrdinalIgnoreCase)
            ? ReadRecipe(paths[0]) : Collect(paths);

    private async Task Collect(string[] paths)
    {
        var data = await RunJob(new { op = "collect", queued = inputs.ToArray(), paths });
        int before = inputs.Count;
        var next = Strings(data.GetProperty("paths"));
        int skipped = data.GetProperty("skipped").GetInt32();
        if (next.Length == before) { Notify($"No files added. Skipped {skipped:N0} duplicates or subfolders."); return; }
        if (!await CanReplace(false)) return;
        ClearReview();
        SetFiles(next, before);
        GoTo(1);
        Notify($"Added {next.Length - before:N0} files. Skipped {skipped:N0} duplicates or subfolders. Nothing has run.");
    }

    private void SetFiles(string[] paths, int selected = 0)
    {
        inputs.Clear();
        inputs.AddRange(paths);
        inputFilter.Text = "";
        RefreshFiles(selected);
        RefreshReviewState();
    }

    private void RefreshFiles(int selected = 0)
    {
        inputList.Items.Clear();
        shownInputs = Enumerable.Range(0, inputs.Count)
            .Where(i => inputs[i].Contains(inputFilter.Text, StringComparison.OrdinalIgnoreCase)).ToArray();
        foreach (int i in shownInputs)
        {
            string path = inputs[i];
            var row = RecipeRow($"{i + 1:000}    {Path.GetFileName(path)}", Path.GetDirectoryName(path) ?? "");
            InputMenu(row, path, i);
            inputList.Items.Add(row);
        }
        builderFiles.Text = inputs.Count == 0 ? "Drop files or folders here to queue them. No recipe will run."
            : $"{inputs.Count:N0} inputs  ·  Preview changes before writing.";
        inputCount.Text = inputs.Count == 0 ? "Add files or a folder to begin."
            : shownInputs.Length == 0 ? $"None of {inputs.Count:N0} inputs match. Reset the filter to see the full queue."
            : $"{shownInputs.Length:N0} shown  ·  {inputs.Count:N0} total  ·  " +
            (inputFilter.Text.Length == 0 ? "Drag rows to change processing order" : "Clear the filter before reordering or clearing the queue");
        if (shownInputs.Length > 0)
        {
            inputList.SelectedIndex = Math.Max(0, Array.IndexOf(shownInputs, Math.Min(selected, inputs.Count - 1)));
            inputList.ScrollIntoView(inputList.SelectedItem);
        }
        else selectedFile.Text = "";
    }

    private Task MoveFile(int step)
    {
        if (inputList.SelectedIndex < 0) { Notify("Choose a file first."); return Task.CompletedTask; }
        int index = shownInputs[inputList.SelectedIndex];
        return EditQueue(index, index + step, step == 0);
    }

    private Task EditQueue(int from, int target, bool remove) => RecipeTask("Updating input order…", async () =>
    {
        if (!remove && inputFilter.Text.Length > 0) { Notify("Clear the filter to reorder the queue."); return; }
        if (target < 0 || target >= inputs.Count || from < 0 || from >= inputs.Count || (!remove && from == target)) return;
        if (!await CanReplace(false)) return;
        ClearReview();
        string path = inputs[from];
        inputs.RemoveAt(from);
        if (!remove) inputs.Insert(target, path);
        RefreshFiles(target);
        RefreshReviewState();
    });

    private async Task ClearFiles()
    {
        if (inputFilter.Text.Length > 0) { Notify("Clear the filter to see the full queue first."); return; }
        if (inputs.Count == 0 || !await ConfirmAsync("Clear the input queue?",
            $"Remove all {inputs.Count:N0} paths and any review edits? No files on disk will be removed.", "Clear queue")) return;
        ClearReview();
        SetFiles([]);
    }

    private Task ChooseDestination() => RecipeTask("Choose an existing local folder…", async () => { await PickDestination(); });

    private async Task<bool> PickDestination()
    {
        if (await OpenFolderAsync() is not string parent) return false;
        destination = (await CallAsync(new { op = "destination", parent })).GetString() ?? "";
        UpdateDestination();
        return destination.Length > 0;
    }

    private void UpdateDestination()
    {
        if (destination.Length == 0) return;
        fileLocation.Text = reviewLocation.Text = CurrentReview
            ? $"New folder: {Path.Combine(destination, Value(plan, "folder"))}"
            : $"Parent: {destination}";
    }

    private Task PreviewRecipe() => RecipeTask("Previewing the recipe without writing files…", async () =>
    {
        if (inputs.Count == 0) { GoTo(1); Notify("Add at least one input file."); return; }
        if (!await CheckRecipe()) { GoTo(0); Notify(validation.Text, InfoBarSeverity.Warning); return; }
        if (!await CanReplace(false)) return;
        await PreviewInputs();
    });

    private async Task PreviewInputs()
    {
        var paths = inputs.ToArray();
        var plan = await RunJob(new { op = "preview", recipe = workflow, paths });
        UsePreview(plan, paths);
    }

    private void UsePreview(JsonElement plan, string[] paths)
    {
        ClearReview();
        ClearHandoff();
        previewSource = workflow.ToJsonString();
        previewPaths = paths;
        reviewFilter.SelectedIndex = 0;
        reviewSearch.Text = "";
        ShowReview(plan, 0);
        GoTo(2);
    }

    private Grid RecipeGuide()
    {
        static Border Section(string title, string detail) => Card(Stack(Heading(title), Text(detail)));
        return RecipePage(
            Section("Build and preview", "Try a Library template or start a new recipe. Add up to 16 steps. Drag rows or use Up and Down to reorder them. File steps come before CSV, ZIP and the optional app handoff. Preview processes the current queue in memory without writing files."),
            Section("Local inputs", "Drop files or folders to add their top-level files. Recipes checks each item before updating your queue. Use up to 256 local files, 128 MiB each and 2 GiB in total. Clear the filter to reorder files. The {index} rename field follows queue order, starting at 001."),
            Section("Prepare photos", "Resize preserves proportions without enlarging. Repeat Adjust image to combine rotations, mirroring or grayscale. Convert image sets the final encoding. Image edits remove embedded metadata. Review shows before and after sizes. Use Photos for Relay to also create an unencrypted ZIP."),
            Section("Review invoices", "Extract before resizing. Text files are read locally. Windows OCR reads pictures and up to 24 unlocked PDF pages with an installed recognition language. Check guesses in Review. Apply corrections to update the proposed names and CSV. Use extracted to return to the original guesses; raw .text.txt files are never edited."),
            Section("Create new copies", "Choose an existing parent, then check the numbered result folder and each proposed file before confirming. Originals are not changed. If an input changes after preview it is skipped. CSV and ZIP use successful copies only. Stop with Esc; any completed files remain."),
            Section("Recover and share", "Results keeps the last ten reports in this session. Retry opens a fresh preview, not another write. For a missing CSV or ZIP, check free space and create a fresh set from Review. Open with Rusty queues only reviewed files in a trusted app. Sending still needs approval in Relay."),
            Section("Keyboard", "Ctrl+N  New recipe     Ctrl+S / Ctrl+Shift+S  Save / save a copy\nCtrl+I / Ctrl+E  Import / export recipe JSON     Ctrl+Z / Ctrl+Y  Undo / redo in Builder\nCtrl+O / Ctrl+Shift+O  Files / folders     Ctrl+D  Choose parent     Ctrl+Enter  Preview\nCtrl+F  Filter     Ctrl+B  Toggle sidebar     Ctrl+Alt+J  Worksets"));
    }
}
