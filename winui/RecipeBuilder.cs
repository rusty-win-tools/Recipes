using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly TextBox recipeName = new() { Header = "Recipe name", MaxLength = 160 };
    private readonly TextBox copyName = new() { Header = "New library name", MaxLength = 160 };
    private readonly TextBlock builderFiles = Text("");
    private readonly Button resumePreview = new() { Content = "Return to review", Visibility = Visibility.Collapsed };
    private readonly Button undoEdit = new() { Content = "Undo", IsEnabled = false };
    private readonly Button redoEdit = new() { Content = "Redo", IsEnabled = false };
    private readonly List<(JsonElement Recipe, int Step)> draftHistory = [];
    private int historyIndex = -1;
    private readonly TextBox exportName = new() { Header = "Export name without .json", MaxLength = 160, IsSpellCheckEnabled = false };
    private readonly TextBlock libraryProblem = Text("");
    private bool libraryBlocked;
    private readonly StackPanel copyForm = new() { Visibility = Visibility.Collapsed, Spacing = 8 };
    private readonly TextBlock validation = Text("");
    private readonly ListView stepList = new() { Height = 265 };
    private readonly StackPanel stepEditor = new() { Spacing = 9 };
    private readonly List<TextBlock> stepNotes = [];
    private readonly ComboBox choices = new() { HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly DispatcherTimer validateLater = new() { Interval = TimeSpan.FromMilliseconds(350) };
    private readonly StackPanel starters = new() { Spacing = 12 };
    private readonly TextBox savedFilter = new() { PlaceholderText = "Find a saved recipe" };
    private readonly ListView savedList = new() { Height = 190 };
    private readonly TextBlock savedHint = Text("");
    private JsonElement[] templates = [], tools = [], book = [], visibleBook = [];
    private JsonElement blank;
    private JsonElement? originalEntry;
    private JsonObject workflow = new();
    private string baseline = "";
    private string[] tokens = [];
    private int draftVersion;
    private bool loadingRecipe;

    private bool DirtyRecipe => initialized && (workflow.ToJsonString() != baseline ||
        (copyForm.Visibility == Visibility.Visible && copyName.Text.Length > 0));
    private static string Field(JsonObject obj, string key) => obj[key]?.GetValue<string>() ?? "";
    private static JsonArray Steps(JsonObject recipe) => recipe["steps"]?.AsArray()
        ?? throw new InvalidOperationException("Reload the recipe before editing.");

    private Grid BuilderPage()
    {
        AutomationProperties.SetName(stepList, "Processing steps in order");
        AutomationProperties.SetName(choices, "Step to add");
        recipeName.TextChanged += (_, _) =>
        {
            if (loadingRecipe || Field(workflow, "name") == recipeName.Text) return;
            workflow["name"] = recipeName.Text;
            RecipeChanged();
        };
        stepList.SelectionChanged += (_, _) => ShowStep();
        stepList.KeyDown += async (_, args) =>
        {
            if (args.Key != Windows.System.VirtualKey.Delete || recipeBusy) return;
            args.Handled = true;
            await GuardAsync(() => EditSteps(0));
        };
        undoEdit.Click += async (_, _) => await GuardAsync(() => RestoreDraft(-1));
        redoEdit.Click += async (_, _) => await GuardAsync(() => RestoreDraft(1));
        resumePreview.Click += (_, _) => GoTo(2);
        validateLater.Tick += async (_, _) =>
        {
            if (recipeBusy) return;
            validateLater.Stop();
            await GuardAsync(async () => { await CheckRecipe(); });
        };
        copyForm.Children.Add(Pair(copyName, Toolbar(ActionButton("Save copy", () => SaveRecipe(true)),
            Local("Cancel", () => copyForm.Visibility = Visibility.Collapsed))));
        var save = Toolbar(ActionButton("Save", () => SaveRecipe(false)), ActionButton("Save a copy", BeginSaveCopy));
        var edit = Card(Stack(Heading("Processing order"), Pair(choices, ActionButton("Add step", () => EditSteps(null))),
            Hint("Drag steps to reorder, or use Ctrl+Up and Ctrl+Down."), stepList,
            Toolbar(ActionButton("Up", () => EditSteps(-1)), ActionButton("Down", () => EditSteps(1)),
                ActionButton("Remove", () => EditSteps(0))), Toolbar(undoEdit, redoEdit)));
        return RecipePage(
            Card(Stack(Pair(recipeName, save), copyForm, validation,
                Toolbar(ActionButton("New recipe", () => ReplaceRecipe(blank, false)), Local("Library", () => GoTo(4)),
                    ActionButton("Add files", PickFiles), Local("Files", () => GoTo(1)), PreviewButton()),
                Pair(builderFiles, resumePreview))),
            Panes(edit, Card(stepEditor)));
    }

    partial void OnPreviewClosed() => validateLater.Stop();

    private void RecipeChanged()
    {
        if (loadingRecipe) return;
        RecordDraft();
        draftVersion++;
        validation.Text = "Checking step settings…";
        validateLater.Stop();
        validateLater.Start();
        RefreshReviewState();
    }

    private Task BeginSaveCopy()
    {
        GoTo(0);
        if (copyForm.Visibility != Visibility.Visible)
            copyName.Text = string.Concat(recipeName.Text.EnumerateRunes().Take(72)) + " copy";
        copyForm.Visibility = Visibility.Visible;
        copyName.Focus(FocusState.Programmatic);
        copyName.SelectAll();
        return Task.CompletedTask;
    }

    private void RecordDraft(bool reset = false)
    {
        if (reset) { draftHistory.Clear(); historyIndex = -1; }
        if (historyIndex + 1 < draftHistory.Count) draftHistory.RemoveRange(historyIndex + 1, draftHistory.Count - historyIndex - 1);
        draftHistory.Add((JsonSerializer.SerializeToElement(workflow), stepList.SelectedIndex));
        if (draftHistory.Count > 64) draftHistory.RemoveAt(0);
        historyIndex = draftHistory.Count - 1;
        UpdateHistory();
    }

    private void UpdateHistory()
    {
        undoEdit.IsEnabled = historyIndex > 0;
        redoEdit.IsEnabled = historyIndex + 1 < draftHistory.Count;
    }

    private Task RestoreDraft(int delta) => RecipeTask("Restoring recipe edits…", async () =>
    {
        int index = historyIndex + delta;
        if (index < 0 || index >= draftHistory.Count) return;
        var saved = draftHistory[index];
        var data = await CallAsync(new { op = "draft", recipe = saved.Recipe });
        UseDraft(data, saved.Step);
        historyIndex = index;
        UpdateHistory();
    });

    private async Task<bool> CheckRecipe()
    {
        validateLater.Stop();
        var version = draftVersion;
        var data = await CallAsync(new { op = "draft", recipe = JsonSerializer.SerializeToElement(workflow) });
        if (version != draftVersion) return false;
        DescribeDraft(data);
        return data.GetProperty("problem").ValueKind == JsonValueKind.Null;
    }

    private void DescribeDraft(JsonElement data)
    {
        string problem = Value(data, "problem");
        var descriptions = data.GetProperty("descriptions");
        var available = data.GetProperty("available");
        for (int i = 0; i < choices.Items.Count; i++)
            if (choices.Items[i] is ComboBoxItem choice) choice.IsEnabled = available[i].GetBoolean();
        if (choices.SelectedIndex < 0 || !available[choices.SelectedIndex].GetBoolean())
            choices.SelectedIndex = Array.FindIndex(available.EnumerateArray().ToArray(), value => value.GetBoolean());
        int count = descriptions.GetArrayLength();
        var summary = $"{count} of 16 steps  ·  {(DirtyRecipe ? "Unsaved edits" : originalEntry.HasValue ? "In library" : "Not saved in library")}";
        validation.Text = problem.Length == 0 ? $"{summary}  ·  Ready for preview" : $"{summary}\n{problem}";
        recipeInfo.Text = $"{recipeName.Text}  ·  {count} steps";
        for (int i = 0; i < Math.Min(count, stepNotes.Count); i++)
        {
            stepNotes[i].Text = Value(descriptions[i], "detail");
            if (stepList.Items[i] is ListViewItem row)
                AutomationProperties.SetName(row, $"Step {i + 1}: {Value(descriptions[i], "label")}, {stepNotes[i].Text}");
        }
    }

    private void UseDraft(JsonElement data, int selected)
    {
        validateLater.Stop();
        draftVersion++;
        loadingRecipe = true;
        try
        {
            workflow = ObjectValue(data.GetProperty("recipe"));
            recipeName.Text = Field(workflow, "name");
            stepList.Items.Clear();
            stepNotes.Clear();
            foreach (var note in data.GetProperty("descriptions").EnumerateArray())
            {
                var detail = Caption(Value(note, "detail"));
                stepNotes.Add(detail);
                var title = Label($"{stepNotes.Count:00}    {Value(note, "label")}");
                var row = new ListViewItem
                {
                    Content = new StackPanel { Children = { title, detail } },
                    HorizontalContentAlignment = HorizontalAlignment.Stretch
                };
                EnableRowDrag(row, stepList, stepNotes.Count - 1);
                stepList.Items.Add(row);
            }
            if (stepNotes.Count > 0)
            {
                stepList.SelectedIndex = Math.Clamp(selected, 0, stepNotes.Count - 1);
                stepList.ScrollIntoView(stepList.SelectedItem);
            }
        }
        finally { loadingRecipe = false; }
        ShowStep();
        DescribeDraft(data);
        RefreshReviewState();
    }

    private async Task OpenRecipe(JsonElement recipe, bool saved)
    {
        var data = await CallAsync(new { op = "draft", recipe });
        LoadDraft(data, saved ? recipe : null);
    }

    private void LoadDraft(JsonElement data, JsonElement? saved)
    {
        copyForm.Visibility = Visibility.Collapsed;
        originalEntry = saved;
        baseline = ObjectValue(data.GetProperty("recipe")).ToJsonString();
        ClearReview();
        UseDraft(data, 0);
        RecordDraft(true);
    }

    private Task ReplaceRecipe(JsonElement recipe, bool saved) => RecipeTask("Opening recipe…", async () =>
    {
        if (!await CanReplace(true)) return;
        await OpenRecipe(recipe, saved);
        GoTo(0);
    });

    private Task EditSteps(int? direction)
    {
        int selected = stepList.SelectedIndex;
        return direction.HasValue ? MoveStep(selected, selected + direction.Value, direction == 0) : AddStep();
    }

    private Task AddStep() => RecipeTask("Adding the next step…", async () =>
    {
        if (choices.SelectedIndex < 0) { Notify("Choose an available step. Recipes support up to 16 steps."); return; }
        var data = await CallAsync(new { op = "draft", recipe = workflow, add = choices.SelectedIndex });
        UseDraft(data, data.GetProperty("selected").GetInt32());
        RecordDraft();
    });

    private Task MoveStep(int from, int target, bool remove = false) => RecipeTask("Checking processing order…", async () =>
    {
        var recipe = workflow.DeepClone().AsObject();
        var steps = Steps(recipe);
        if (from < 0 || from >= steps.Count) { Notify("Select a step first."); return; }
        if (target < 0 || target >= steps.Count || (!remove && from == target)) return;
        var step = steps[from];
        steps.RemoveAt(from);
        if (!remove) steps.Insert(target, step);
        var data = await CallAsync(new { op = "draft", recipe });
        UseDraft(data, target);
        RecordDraft();
    });

    private TextBox StepText(JsonObject step, string key, string label)
    {
        var input = new TextBox { Header = label, MaxLength = 160, Text = Field(step, key), IsSpellCheckEnabled = false };
        input.TextChanged += (_, _) =>
        {
            if (input.Text == Field(step, key)) return;
            step[key] = input.Text;
            RecipeChanged();
        };
        return input;
    }

    private NumberBox StepNumber(JsonObject step, string key, string label, int max)
    {
        var box = new NumberBox
        {
            Header = label, Minimum = 1, Maximum = max, SmallChange = 1, Value = step[key]?.GetValue<int>() ?? 1,
            SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Inline
        };
        box.ValueChanged += (_, _) =>
        {
            step[key] = double.IsInteger(box.Value) ? (int)box.Value : 0;
            RecipeChanged();
        };
        return box;
    }

    private ComboBox StepChoice(JsonObject step, string key, string title, string[] values, string[]? names = null)
    {
        var box = new ComboBox
        {
            Header = title, HorizontalAlignment = HorizontalAlignment.Stretch,
            ItemsSource = names ?? values, SelectedIndex = Array.IndexOf(values, Field(step, key))
        };
        box.SelectionChanged += (_, _) =>
        {
            if (box.SelectedIndex < 0) return;
            step[key] = values[box.SelectedIndex];
            RecipeChanged();
        };
        return box;
    }

    private void ShowStep()
    {
        if (loadingRecipe) return;
        stepEditor.Children.Clear();
        int index = stepList.SelectedIndex;
        if (index < 0 || Steps(workflow)[index] is not JsonObject step)
        {
            stepEditor.Children.Add(Heading("Build a workflow"));
            stepEditor.Children.Add(Text("Add a step or choose a template from Library. Change their order to customize the result."));
            return;
        }
        stepEditor.Children.Add(Heading($"Step {index + 1} settings"));
        void Add(FrameworkElement element) => stepEditor.Children.Add(element);
        switch (Field(step, "step"))
        {
            case "resize":
                Add(StepNumber(step, "width", "Maximum width (px)", 8192));
                Add(StepNumber(step, "height", "Maximum height (px)", 8192));
                Add(Hint("Fit within both edges, keeping proportions without enlarging. Photo edits re-encode still images without embedded metadata."));
                break;
            case "adjust":
                Add(StepChoice(step, "effect", "Adjustment", ["RotateLeft", "RotateRight", "Flip", "Grayscale"],
                    ["Rotate left 90°", "Rotate right 90°", "Mirror horizontally", "Grayscale"]));
                Add(Hint("Repeat this step to combine effects. Moving it before Resize can change the output dimensions."));
                break;
            case "convert":
                var format = StepChoice(step, "format", "Final image format", ["WebP", "JPEG", "PNG"]);
                var quality = StepNumber(step, "quality", "JPEG quality (1–100)", 100);
                quality.Visibility = ShowIf(format.SelectedIndex == 1);
                format.SelectionChanged += (_, _) => quality.Visibility = ShowIf(format.SelectedIndex == 1);
                Add(format);
                Add(quality);
                Add(Hint("WebP and PNG are lossless. JPEG fills transparent areas with white. All photos are converted to 8-bit color."));
                break;
            case "extract":
                Add(StepChoice(step, "dates", "Ambiguous dates", ["MonthFirst", "DayFirst"], ["Month first  ·  MM/DD", "Day first  ·  DD/MM"]));
                Add(Hint("Read text files or use offline Windows OCR on still images and up to 24 PDF pages. Extract before resizing. Check invoice fields on Review."));
                Add(Hint("Each result includes a separate .text.txt file with the original extracted text."));
                break;
            case "rename":
                var pattern = StepText(step, "pattern", "Pattern without extension");
                Add(pattern);
                var field = new ComboBox { ItemsSource = tokens, SelectedIndex = 0, HorizontalAlignment = HorizontalAlignment.Stretch };
                AutomationProperties.SetName(field, "Rename field");
                Add(Pair(field, Local("Append", () =>
                {
                    if (field.SelectedItem is not string token) return;
                    if (pattern.Text.EnumerateRunes().Count() + token.Length > 80) { Notify("Patterns can have up to 80 characters."); return; }
                    pattern.Text += token;
                })));
                Add(Hint("{index} follows input order. {modified} uses UTC. Invoice date, month, vendor and number require Extract text first. Duplicate names are numbered."));
                break;
            case "organize":
                Add(StepChoice(step, "by", "Group copies by", ["InvoiceMonth", "ModifiedMonth", "FileType"],
                    ["Invoice month", "Modified month (UTC)", "Output extension"]));
                Add(Hint("Invoice month requires Extract text first. Missing dates go into Undated unless corrected on Review."));
                break;
            case "spreadsheet":
                Add(StepText(step, "name", "Spreadsheet name without .csv"));
                var excerpt = new CheckBox { Content = "Include a 240-character text excerpt", IsChecked = step["excerpt"]?.GetValue<bool>() };
                excerpt.Click += (_, _) => { step["excerpt"] = excerpt.IsChecked == true; RecipeChanged(); };
                Add(excerpt);
                Add(Hint("The UTF-8 CSV contains successful copies only. Excerpts require Extract text and may contain sensitive information."));
                break;
            case "compress":
                Add(StepText(step, "name", "ZIP name without .zip"));
                Add(StepNumber(step, "level", "Compression level (1 fast – 9 dense)", 9));
                Add(Hint("Keep individual results and add an unencrypted ZIP of successful copies, extracted text and any saved CSV."));
                break;
            case "handoff":
                Add(StepChoice(step, "tool", "Suggest an app in Results", tools.Select(item => Value(item, "id")).ToArray(),
                    tools.Select(item => Value(item, "name")).ToArray()));
                Add(Hint("Nothing opens automatically. Review the executable and file list in Results before queueing. Sending still needs approval in Relay."));
                break;
        }
    }

    private Grid LibraryPage()
    {
        AutomationProperties.SetName(savedList, "Saved recipes");
        AutomationProperties.SetName(savedFilter, "Filter saved recipes");
        savedFilter.TextChanged += (_, _) => ShowBook();
        libraryProblem.Visibility = Visibility.Collapsed;
        var saved = Card(Stack(Pair(Heading("Saved here"), ActionButton("Reload", () => LoadLibrary(true))),
            libraryProblem, savedFilter, savedHint, savedList, Toolbar(ActionButton("Open recipe", OpenSaved, true), ActionButton("Remove…", RemoveSaved)),
            ActionButton("Show library folder", ShowLibraryFolder)));
        return RecipePage(Panes(Card(starters), saved), Card(Stack(Heading("Recipe files"),
            Hint("Share only the name, steps and settings. No inputs, destinations, invoice corrections or results are included."),
            exportName, Toolbar(ActionButton("Import JSON", ImportRecipe), ActionButton("Export current JSON", ExportRecipe), ActionButton("Save a copy", BeginSaveCopy)))));
    }

    private void BuildTemplates()
    {
        string[] descriptions = [
            "Fit photos to 1,920 px, convert to WebP and make Photos.zip. Relay is optional.",
            "Extract text, review invoice fields, organize copies by month and export Invoices.csv.",
            "Group copies by modified month, then create a register and ZIP."
        ];
        starters.Children.Clear();
        starters.Children.Add(Heading("Start from a template"));
        for (int i = 0; i < templates.Length; i++)
        {
            var item = templates[i];
            starters.Children.Add(Stack(ActionButton(Value(item, "name"), () => ReplaceRecipe(item, false)), Hint(descriptions[i])));
        }
        starters.Children.Add(ActionButton("New blank recipe", () => ReplaceRecipe(blank, false)));
    }

    private Task LoadLibrary(bool reload) => RecipeTask("Reading your local library…", async () =>
    {
        try
        {
            SetBook(await CallAsync(new { op = "library", reload = reload || libraryBlocked }));
            libraryProblem.Visibility = Visibility.Collapsed;
            libraryBlocked = false;
        }
        catch (PreviewException error)
        {
            libraryBlocked = true;
            libraryProblem.Text = $"Library unavailable. Check library.json, then reload. Export to JSON to keep your edits.\n{error.Message}";
            libraryProblem.Visibility = Visibility.Visible;
            book = [];
            ShowBook();
        }
    });

    private Task ShowLibraryFolder() => RecipeTask("Checking the library folder…", async () =>
    {
        var path = await CallAsync(new { op = "libraryFolder" });
        var folder = await Windows.Storage.StorageFolder.GetFolderFromPathAsync(path.GetString() ?? "");
        if (!await Windows.System.Launcher.LaunchFolderAsync(folder)) Notify("Windows could not show the library folder.");
    });

    private void SetBook(JsonElement items)
    {
        book = items.EnumerateArray().ToArray();
        ShowBook();
    }

    private void ShowBook()
    {
        savedList.Items.Clear();
        visibleBook = book.Where(item => Value(item, "name").Contains(savedFilter.Text, StringComparison.OrdinalIgnoreCase)).ToArray();
        foreach (var item in visibleBook)
        {
            var steps = item.GetProperty("steps").EnumerateArray().Select(step => Value(step, "step"));
            var row = RecipeRow(Value(item, "name"), string.Join(" → ", steps));
            row.DoubleTapped += async (_, _) => await GuardAsync(() => ReplaceRecipe(item, true));
            var menu = new MenuFlyout();
            menu.Items.Add(RecipeMenu("Open recipe", () => ReplaceRecipe(item, true)));
            menu.Items.Add(RecipeMenu("Remove from library…", () => { savedList.SelectedItem = row; return RemoveSaved(); }));
            row.ContextFlyout = menu;
            savedList.Items.Add(row);
        }
        savedHint.Text = libraryBlocked ? "Library changes disabled." : book.Length == 0 ? "Save a workflow in Builder to keep it here." : $"{visibleBook.Length} shown  ·  {book.Length} of 128 saved";
        if (visibleBook.Length > 0) savedList.SelectedIndex = 0;
    }

    private Task OpenSaved()
    {
        if (savedList.SelectedIndex < 0) { Notify("Choose a saved recipe."); return Task.CompletedTask; }
        return ReplaceRecipe(visibleBook[savedList.SelectedIndex], true);
    }

    private Task SaveRecipe(bool copy) => RecipeTask("Saving the recipe…", async () =>
    {
        if (libraryBlocked) { Notify("Reload Library first, or export a JSON copy."); return; }
        var recipe = workflow.DeepClone().AsObject();
        if (copy) recipe["name"] = copyName.Text;
        var data = await CallAsync(new { op = "draft", recipe });
        if (Value(data, "problem") is { Length: > 0 } problem) { Notify(problem, InfoBarSeverity.Warning); return; }
        JsonElement? previous = copy ? null : originalEntry;
        if (previous.HasValue && !await ConfirmAsync("Update the saved recipe?",
            $"Replace “{Value(previous.Value, "name")}” with “{Field(recipe, "name")}” and its current steps?", "Update")) return;
        SetBook(await CallAsync(new { op = "save", recipe, previous }));
        savedFilter.Text = "";
        originalEntry = data.GetProperty("recipe");
        baseline = ObjectValue(originalEntry.Value).ToJsonString();
        copyForm.Visibility = Visibility.Collapsed;
        UseDraft(data, stepList.SelectedIndex);
        if (copy) RecordDraft(true);
        Notify("Recipe saved in the local library.", InfoBarSeverity.Success);
    });

    private Task RemoveSaved() => RecipeTask("Checking the saved recipe…", async () =>
    {
        if (savedList.SelectedIndex < 0) { Notify("Choose a saved recipe."); return; }
        var recipe = visibleBook[savedList.SelectedIndex];
        string name = Value(recipe, "name");
        if (!await ConfirmAsync("Remove this saved recipe?", $"Remove “{name}” from the library? Files and results stay on disk.", "Remove")) return;
        SetBook(await CallAsync(new { op = "remove", recipe }));
        if (originalEntry is JsonElement previous && Value(previous, "name") == name)
        {
            originalEntry = null;
            baseline = "";
            await CheckRecipe();
        }
        Notify("Recipe removed from the library.");
    });

    private Task ImportRecipe() => RecipeTask("Checking the recipe file…", async () =>
    {
        if (await OpenFileAsync(".json") is string path) await ReadRecipe(path);
    });

    private async Task ReadRecipe(string path)
    {
        var item = await CallAsync(new { op = "import", path });
        var steps = string.Join(" → ", item.GetProperty("steps").EnumerateArray().Select(step => Value(step, "step")));
        if (!await ConfirmAsync("Open recipe in Builder?", $"{Value(item, "name")}\n{steps}\n\n{path}\nNothing will be run or saved.", "Open recipe")) return;
        if (!await CanReplace(true)) return;
        await OpenRecipe(item, false);
        GoTo(0);
        Notify("Review the imported steps. Choose Save to keep a library copy.");
    }

    private Task ExportRecipe() => RecipeTask("Checking the current recipe…", async () =>
    {
        if (!await CheckRecipe()) { Notify(validation.Text, InfoBarSeverity.Warning); return; }
        if (await OpenFolderAsync() is not string parent) return;
        string name = string.IsNullOrWhiteSpace(exportName.Text) ? recipeName.Text : exportName.Text.Trim();
        if (name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0) { Notify("Choose an export name, not a path."); return; }
        if (!await ConfirmAsync("Export this recipe?", $"Create {Path.Combine(parent, name + ".json")}\nOnly the name, steps and settings are saved. Existing files are never replaced.", "Export")) return;
        var path = await CallAsync(new { op = "export", recipe = workflow, parent, name });
        exportName.Text = "";
        Notify($"Saved {path.GetString()}", InfoBarSeverity.Success);
    });
}
