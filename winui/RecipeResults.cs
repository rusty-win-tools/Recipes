using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly List<JsonElement> reports = [];
    private readonly ComboBox history = new() { Header = "Runs in this session", HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly TextBlock reportHint = Text("Create copies from Review to see saved files, skipped inputs and errors here.");
    private readonly StackPanel resultBody = new() { Visibility = Visibility.Collapsed, Spacing = 10 };
    private readonly CheckBox problemsOnly = new() { Content = "Needs attention" };
    private readonly ListView outcomes = new() { Height = 220 };
    private readonly TextBlock outcomeDetail = Text("");
    private readonly TextBlock reportInfo = Text("");
    private readonly ListView savedFiles = new() { Height = 220, SelectionMode = ListViewSelectionMode.Extended };
    private readonly TextBlock savedPath = Text("");
    private readonly ComboBox handoffTool = new() { Header = "Open in", HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly ComboBox handoffScope = new()
    {
        Header = "Files to queue", HorizontalAlignment = HorizontalAlignment.Stretch,
        Items = { "Selected saved files", "All copies", "Copies, text and CSV" }, SelectedIndex = 0
    };
    private readonly StackPanel handoffReview = new() { Visibility = Visibility.Collapsed, Spacing = 8 };
    private readonly CheckBox checkedHandoff = new() { Content = "I trust this executable and reviewed the selected files." };
    private readonly TextBlock handoffPaths = Text("");
    private readonly TextBlock programPath = Text("");
    private JsonElement activeReport;
    private JsonElement[] visibleOutcomes = [], outputFiles = [];
    private ulong handoffToken;
    private string handoffSummary = "";

    private Grid ResultsPage()
    {
        AutomationProperties.SetName(outcomes, "Outcomes by input file");
        AutomationProperties.SetName(savedFiles, "Files from successful copies and aggregates");
        history.SelectionChanged += (_, _) =>
        {
            if (history.SelectedIndex >= 0) ShowReport(reports[history.SelectedIndex]);
        };
        problemsOnly.Click += (_, _) => FilterOutcomes();
        outcomes.SelectionChanged += (_, _) => DescribeOutcome();
        savedFiles.SelectionChanged += (_, _) =>
        {
            ClearHandoff();
            if (savedFiles.SelectedIndex < 0) { savedPath.Text = ""; return; }
            savedPath.Text = savedFiles.SelectedItems.Count > 1 ? $"{savedFiles.SelectedItems.Count:N0} outputs selected"
                : Value(outputFiles[savedFiles.SelectedIndex], "path");
            handoffScope.SelectedIndex = 0;
        };
        handoffScope.SelectionChanged += (_, _) => ClearHandoff();
        handoffTool.SelectionChanged += (_, _) => ClearHandoff();
        handoffReview.Children.Add(Heading("Check the application and file list"));
        handoffReview.Children.Add(programPath);
        handoffReview.Children.Add(new ScrollViewer { MaxHeight = 215, Content = handoffPaths });
        handoffReview.Children.Add(checkedHandoff);
        handoffReview.Children.Add(Toolbar(ActionButton("Open and queue…", LaunchHandoff, true), Local("Cancel", ClearHandoff)));
        var files = Card(Stack(Heading("Saved outputs"), Hint("Use Ctrl or Shift to select multiple outputs."), savedFiles, savedPath,
            Toolbar(ActionButton("Show in folder", RevealSaved), ActionButton("Copy paths", CopySavedPaths)),
            ActionButton("Use copies as inputs…", QueueCopies)));
        var rows = Card(Stack(Pair(Heading("Inputs"), problemsOnly), outcomes, outcomeDetail,
            Toolbar(ActionButton("Retry selected…", RetrySelected), ActionButton("Retry problems…", Retry)),
            Toolbar(Local("Select copy", () => SelectOutput(0)), Local("Select text", () => SelectOutput(1)))));
        resultBody.Children.Add(Card(Stack(Pair(history, ActionButton("Open folder", OpenResults)), reportInfo,
            ActionButton("Copy run details", () => CopyRecipeText(reportInfo.Text)))));
        resultBody.Children.Add(Panes(rows, files));
        resultBody.Children.Add(Card(Stack(Heading("Open with Rusty"), Pair(handoffTool, handoffScope, true),
            Hint("This only queues files in another app. Close any running copy first. Transfers require separate approval in Relay."),
            ActionButton("Review handoff", PrepareHandoff), handoffReview)));
        return RecipePage(Pair(reportHint, Local("Go to review", () => GoTo(2))), resultBody);
    }

    private void AddReport(JsonElement data)
    {
        history.ItemsSource = null;
        reports.Insert(0, data);
        if (reports.Count > 10) reports.RemoveAt(reports.Count - 1);
        history.ItemsSource = reports.Select(report =>
            $"Run {report.GetProperty("id").GetUInt64()}  ·  {Value(report.GetProperty("recipe"), "name")}").ToArray();
        history.SelectedIndex = 0;
        reportHint.Text = "Up to ten run reports are kept in this session. Retry opens a fresh preview.";
        resultBody.Visibility = Visibility.Visible;
    }

    private void ShowReport(JsonElement report)
    {
        activeReport = report;
        ClearHandoff();
        int retry = report.GetProperty("retry").GetArrayLength();
        int failed = report.GetProperty("rows").EnumerateArray().Count(row => Value(row, "status") == "Failed");
        int saved = report.GetProperty("saved").GetInt32();
        int excluded = report.GetProperty("rows").GetArrayLength() - saved - retry;
        string status = report.GetProperty("cancelled").GetBoolean() ? "Cancelled  ·  Completed files remain\n" : "";
        reportInfo.Text = $"{status}{saved} saved  ·  {excluded} excluded  ·  {failed} failed  ·  {retry - failed} cancelled\n{Value(report, "root")}";
        if (report.GetProperty("csv").GetString() is string csv) reportInfo.Text += $"\nCSV: {Path.GetFileName(csv)}";
        if (report.GetProperty("zip").GetString() is string zip) reportInfo.Text += $"\nArchive: {Path.GetFileName(zip)}";
        foreach (string issue in Strings(report.GetProperty("errors"))) reportInfo.Text += $"\n{issue}";
        if (report.GetProperty("errors").GetArrayLength() > 0 || report.GetProperty("cancelled").GetBoolean())
            reportInfo.Text += "\nFor a missing CSV or ZIP, check space and permissions, then create a fresh set from Review.";
        problemsOnly.IsChecked = false;
        FilterOutcomes();
        savedFiles.Items.Clear();
        outputFiles = report.GetProperty("files").EnumerateArray().ToArray();
        foreach (var file in outputFiles)
        {
            string path = Value(file, "path");
            var row = RecipeRow(Path.GetRelativePath(Value(report, "root"), path), $"{file.GetProperty("bytes").GetUInt64():N0} bytes");
            int index = file.GetProperty("index").GetInt32();
            var menu = new MenuFlyout();
            menu.Items.Add(RecipeMenu("Show in folder", () => RevealSaved(index)));
            menu.Items.Add(RecipeMenu("Copy output path", () => CopyRecipeText(path)));
            row.ContextFlyout = menu;
            row.DoubleTapped += async (_, _) => await GuardAsync(() => RevealSaved(index));
            savedFiles.Items.Add(row);
        }
        if (outputFiles.Length > 0) savedFiles.SelectedIndex = 0;
        else savedPath.Text = "No complete files available to queue.";
        var suggested = Value(report, "tool");
        handoffTool.SelectedIndex = Math.Max(0, Array.FindIndex(tools, tool => Value(tool, "id") == suggested));
        handoffScope.SelectedIndex = suggested is "ImageConverter" or "FileCompressor"
            || (suggested == "Relay" && report.GetProperty("zip").ValueKind == JsonValueKind.Null) ? 1 : 0;
    }

    private void FilterOutcomes()
    {
        outcomes.Items.Clear();
        visibleOutcomes = activeReport.GetProperty("rows").EnumerateArray()
            .Where(item => problemsOnly.IsChecked != true || item.GetProperty("retry").GetBoolean()).ToArray();
        foreach (var item in visibleOutcomes)
        {
            string source = Value(item, "source");
            string? error = item.GetProperty("error").GetString();
            var files = Strings(item.GetProperty("files"));
            var row = RecipeRow($"{Value(item, "status")}  ·  {Path.GetFileName(source)}",
                error ?? (files.Length > 0 ? Path.GetFileName(files[0]) : item.GetProperty("retry").GetBoolean() ? "Not completed" : "Excluded in Review"));
            var menu = new MenuFlyout();
            menu.Items.Add(RecipeMenu("Copy input path", () => CopyRecipeText(source)));
            if (error != null) menu.Items.Add(RecipeMenu("Copy error", () => CopyRecipeText(error)));
            if (item.GetProperty("retry").GetBoolean()) menu.Items.Add(RecipeMenu("Retry this input…", () => RetryFiles([source])));
            int input = item.GetProperty("index").GetInt32();
            for (int i = 0; i < files.Length; i++)
            {
                int file = i;
                string path = files[file];
                menu.Items.Add(RecipeMenu(file == 0 ? "Show copy in folder" : "Show extracted text in folder",
                    () => RevealOutcome(input, file)));
                menu.Items.Add(RecipeMenu($"Copy path: {Path.GetFileName(path)}", () => CopyRecipeText(path)));
            }
            row.ContextFlyout = menu;
            outcomes.Items.Add(row);
        }
        if (visibleOutcomes.Length > 0) outcomes.SelectedIndex = 0;
        else outcomeDetail.Text = "No files need attention.";
    }

    private void DescribeOutcome()
    {
        if (outcomes.SelectedIndex < 0) return;
        var row = visibleOutcomes[outcomes.SelectedIndex];
        outcomeDetail.Text = $"{Value(row, "status")}: {Value(row, "source")}";
        if (row.GetProperty("error").GetString() is string issue) outcomeDetail.Text += "\n" + issue;
        foreach (string output in Strings(row.GetProperty("files"))) outcomeDetail.Text += $"\nSaved: {output}";
    }

    private void SelectOutput(int side)
    {
        if (outcomes.SelectedIndex < 0) { Notify("Select an input outcome first."); return; }
        string[] files = Strings(visibleOutcomes[outcomes.SelectedIndex].GetProperty("files"));
        if (side >= files.Length) { Notify(side == 0 ? "No saved copy for this input." : "No separate text file for this input."); return; }
        int index = Array.FindIndex(outputFiles, file => Value(file, "path") == files[side]);
        if (index < 0) { Notify("This partial result is not available for handoff. Check the run folder."); return; }
        savedFiles.SelectedItems.Clear();
        savedFiles.SelectedIndex = index;
        savedFiles.ScrollIntoView(savedFiles.SelectedItem);
    }

    private int[] SavedIndices() => savedFiles.SelectedItems.Select(item => savedFiles.Items.IndexOf(item))
        .Where(index => index >= 0 && index < outputFiles.Length).Order().ToArray();

    private Task CopySavedPaths() => CopyRecipeText(string.Join(Environment.NewLine,
        SavedIndices().Select(index => Value(outputFiles[index], "path"))));

    private Task RevealSaved()
    {
        if (savedFiles.SelectedItems.Count != 1) { Notify("Select one saved file to show."); return Task.CompletedTask; }
        return RevealSaved(savedFiles.SelectedIndex);
    }

    private Task RevealSaved(int index) => RecipeTask("Checking this output…", async () =>
        await RevealLocalFile(await CallAsync(new { op = "output", report = activeReport.GetProperty("id").GetUInt64(), index })));

    private Task RevealOutcome(int item, int file) => RecipeTask("Checking this completed file…", async () =>
        await RevealLocalFile(await CallAsync(new { op = "outcomeFile", report = activeReport.GetProperty("id").GetUInt64(), item, file })));

    private Task OpenResults() => RecipeTask("Checking the results folder…", async () =>
    {
        var path = await CallAsync(new { op = "folder", report = activeReport.GetProperty("id").GetUInt64() });
        var folder = await Windows.Storage.StorageFolder.GetFolderFromPathAsync(path.GetString() ?? "");
        if (!await Windows.System.Launcher.LaunchFolderAsync(folder)) Notify("Windows could not open the results folder.");
    });

    private Task QueueCopies() => RecipeTask("Verifying saved copies…", async () =>
    {
        var selection = await RunJob(new { op = "copies", report = activeReport.GetProperty("id").GetUInt64() });
        var paths = Strings(selection.GetProperty("paths"));
        if (!await ConfirmAsync("Use saved copies as inputs?",
            $"Replace your current queue with {paths.Length} saved copies? Review edits will be lost. No processing will start.", "Use copies")) return;
        ClearReview();
        SetFiles(paths);
        GoTo(1);
    });

    private Task Retry() => RetryFiles(Strings(activeReport.GetProperty("retry")));

    private Task RetrySelected()
    {
        if (outcomes.SelectedIndex < 0 || !visibleOutcomes[outcomes.SelectedIndex].GetProperty("retry").GetBoolean())
        {
            Notify("Choose a failed or cancelled input first.");
            return Task.CompletedTask;
        }
        return RetryFiles([Value(visibleOutcomes[outcomes.SelectedIndex], "source")]);
    }

    private Task RetryFiles(string[] paths) => RecipeTask("Checking inputs to retry…", async () =>
    {
        if (paths.Length == 0) { Notify("No failed or cancelled inputs to retry."); return; }
        var recipe = activeReport.GetProperty("recipe");
        bool replace = ObjectValue(recipe).ToJsonString() != workflow.ToJsonString();
        if (!await ConfirmAsync("Preview failed and cancelled inputs?",
            $"Replace the current queue with {paths.Length} inputs and preview “{Value(recipe, "name")}” again? No files will be written.", "Preview")) return;
        if (!await CanReplace(replace)) return;
        var draft = await CallAsync(new { op = "draft", recipe });
        var selection = await RunJob(new { op = "collect", queued = Array.Empty<string>(), paths });
        paths = Strings(selection.GetProperty("paths"));
        var plan = await RunJob(new { op = "preview", recipe, paths });
        if (replace) LoadDraft(draft, null);
        SetFiles(paths);
        UsePreview(plan, paths);
    });

    private void ClearHandoff()
    {
        handoffReview.Visibility = Visibility.Collapsed;
        checkedHandoff.IsChecked = false;
        handoffToken = 0;
        handoffSummary = handoffPaths.Text = programPath.Text = "";
    }

    private Task PrepareHandoff() => RecipeTask("Checking your selected app and outputs…", async () =>
    {
        ClearHandoff();
        string[] scopes = ["selected", "copies", "contents"];
        if (handoffTool.SelectedIndex < 0 || handoffScope.SelectedIndex < 0) { Notify("Choose a target and files."); return; }
        int[] indices = SavedIndices();
        if (handoffScope.SelectedIndex == 0 && indices.Length == 0) { Notify("Select one or more saved outputs."); return; }
        var data = await CallAsync(new
        {
            op = "handoff", report = activeReport.GetProperty("id").GetUInt64(), indices,
            tool = Value(tools[handoffTool.SelectedIndex], "id"), scope = scopes[handoffScope.SelectedIndex]
        });
        string[] paths = Strings(data.GetProperty("files"));
        handoffToken = data.GetProperty("token").GetUInt64();
        handoffSummary = $"{Value(data, "app")}  ·  {paths.Length} files\n{Value(data, "executable")}";
        programPath.Text = handoffSummary;
        handoffPaths.Text = string.Join("\n", paths);
        handoffReview.Visibility = Visibility.Visible;
    });

    private Task LaunchHandoff() => RecipeTask("Checking the reviewed handoff…", async () =>
    {
        if (handoffToken == 0 || checkedHandoff.IsChecked != true) { Notify("Check the executable and file list first."); return; }
        if (!await ConfirmAsync("Open this app and queue the reviewed files?", handoffSummary + "\nNo transfer is started.", "Open and queue")) return;
        var token = handoffToken;
        ClearHandoff();
        var result = await RunJob(new { op = "launch", token });
        Notify($"Requested {Value(result, "app")}. Check its queue before continuing.", InfoBarSeverity.Success);
    });
}
