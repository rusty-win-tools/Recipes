using System.Globalization;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Storage.Streams;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly Border reviewStart = new();
    private readonly Border reviewStale = new() { Visibility = Visibility.Collapsed };
    private readonly StackPanel reviewBody = new() { Visibility = Visibility.Collapsed, Spacing = 12 };
    private readonly StackPanel reviewSummary = new() { Visibility = Visibility.Collapsed, Spacing = 8 };
    private readonly TextBlock reviewStats = Text("");
    private readonly ListView reviewedItems = new() { MaxHeight = 310 };
    private readonly TextBlock reviewCount = Text("");
    private readonly TextBox reviewSearch = new() { PlaceholderText = "Find input or proposed name" };
    private readonly ComboBox reviewFilter = new() { Items = { "All files", "Errors", "Included", "Excluded" }, SelectedIndex = 0 };
    private readonly TextBlock reviewItem = Text("");
    private readonly CheckBox include = new() { Content = "Include this copy", Visibility = Visibility.Collapsed };
    private readonly StackPanel photoPanel = new() { Visibility = Visibility.Collapsed, Spacing = 6 };
    private readonly Image before = new() { Height = 132 }, after = new() { Height = 132 };
    private readonly TextBlock beforeSize = Text(""), afterSize = Text("");
    private readonly StackPanel invoice = new() { Visibility = Visibility.Collapsed, Spacing = 7 };
    private readonly TextBlock rawText = Text("");
    private readonly TextBox date = new() { Header = "Date (YYYY-MM-DD)", PlaceholderText = "Undated", MaxLength = 10 };
    private readonly TextBox vendor = new() { Header = "Vendor", PlaceholderText = "Unknown", MaxLength = 192 };
    private readonly TextBox number = new() { Header = "Invoice number", MaxLength = 192 };
    private readonly TextBox total = new() { Header = "Total", MaxLength = 192 };
    private readonly TextBlock correctionHint = Text("");
    private readonly Dictionary<int, (string Date, string Vendor, string Number, string Total)> extracted = [];
    private readonly StackPanel csvActions = new() { Visibility = Visibility.Collapsed, Spacing = 8 };
    private readonly TextBlock csvText = Text("");
    private readonly ScrollViewer csvScroll = new() { Height = 190, Visibility = Visibility.Collapsed };
    private JsonElement plan;
    private JsonElement? currentReading;
    private JsonElement[] previewRows = [], filteredRows = [];
    private ulong revision;
    private int inspectorVersion;
    private string? previewSource;
    private string[] previewPaths = [];
    private bool editedReview, pendingFields;

    private bool CurrentReview => revision != 0 && workflow.ToJsonString() == previewSource && inputs.SequenceEqual(previewPaths);
    private int SelectedInput => reviewedItems.SelectedIndex < 0 ? -1 : filteredRows[reviewedItems.SelectedIndex].GetProperty("index").GetInt32();

    private static Grid ReviewColumns(FrameworkElement names, string original, string proposed, bool header = false) =>
        RustyUi.Cells((names, 2.55), (RustyUi.Cell(original, numeric: true, muted: header), 1.1),
            (RustyUi.Cell(proposed, numeric: true, muted: header), 1.1));

    private Grid ReviewPage()
    {
        AutomationProperties.SetName(reviewedItems, "Proposed input and output names");
        AutomationProperties.SetName(reviewFilter, "Filter preview by status");
        AutomationProperties.SetName(reviewSearch, "Find an input or proposed name in Review");
        AutomationProperties.SetName(before, "Before image edits");
        AutomationProperties.SetName(after, "Encoded copy");
        reviewedItems.SelectionChanged += async (_, _) => await GuardAsync(InspectInput);
        reviewFilter.SelectionChanged += (_, _) => FilterReview(SelectedInput);
        reviewSearch.TextChanged += (_, _) => FilterReview(SelectedInput);
        include.Click += async (_, _) => await GuardAsync(() => SetIncluded(SelectedInput, include.IsChecked == true));
        photoPanel.Children.Add(RustyUi.Pair(RustyUi.Inset(Stack(Label("Before"), before, beforeSize)),
            RustyUi.Inset(Stack(Label("After"), after, afterSize)), 305));
        foreach (var field in new[] { date, vendor, number, total })
            field.TextChanged += (_, _) => CheckFields();
        invoice.Children.Add(Heading("Check invoice fields"));
        invoice.Children.Add(Hint("Corrections update names, grouping and CSV, not the extracted text. Use up to 96 characters per field."));
        invoice.Children.Add(RustyUi.Pair(date, total, 335));
        invoice.Children.Add(RustyUi.Pair(vendor, number, 375));
        invoice.Children.Add(correctionHint);
        invoice.Children.Add(RustyUi.Toolbar(ActionButton("Apply fields", SaveFields), Local("Reset", () => SetFields(currentReading)),
            Local("Use extracted", RestoreExtracted)));
        invoice.Children.Add(new Expander
        {
            Header = "Extracted text", HorizontalAlignment = HorizontalAlignment.Stretch,
            Content = Stack(ActionButton("Copy full text", () => CopyRecipeText(rawText.Text)),
                new ScrollViewer { MaxHeight = 230, Content = rawText })
        });
        csvText.FontFamily = new FontFamily("Consolas");
        csvText.TextWrapping = TextWrapping.NoWrap;
        csvScroll.HorizontalScrollBarVisibility = ScrollBarVisibility.Auto;
        csvScroll.HorizontalScrollMode = ScrollMode.Enabled;
        csvScroll.Content = csvText;
        csvActions.Children.Add(RustyUi.Toolbar(ActionButton("Preview CSV", ShowCsv), ActionButton("Copy CSV", CopyCsv),
            Local("Hide CSV", () => csvScroll.Visibility = Visibility.Collapsed)));
        csvActions.Children.Add(csvScroll);
        reviewStart.Child = RustyUi.Empty("\uE890", "Preview before creating copies",
            "Add files and preview the recipe to compare names and sizes, exclude inputs and correct extracted fields. No files will be written.");
        reviewStale.Child = RustyUi.Empty("\uE777", "Preview is out of date",
            "Your steps or input order changed. Run a fresh preview to review the new copies.");
        reviewSummary.Children.Add(reviewStats);
        reviewSummary.Children.Add(csvActions);
        var actions = RustyUi.Toolbar(Local("Edit steps", () => GoTo(0)), Local("Files", () => GoTo(1)),
            ActionButton("Choose parent", ChooseDestination), PreviewButton());
        var summary = Card(Stack(RustyUi.Pair(reviewLocation, actions, 760), reviewSummary));
        var reset = Local("Reset", () =>
        {
            if (!ReadyToReview()) return;
            reviewSearch.Text = "";
            reviewFilter.SelectedIndex = 0;
        });
        var left = Card(Stack(Beside(Heading("Proposed names"), reviewFilter), Beside(reviewSearch, reset), reviewCount,
            TableHeader(ReviewColumns(RustyUi.Cell("Input / proposed copy", muted: true), "Before (B)", "After (B)", true)),
            reviewedItems, RustyUi.Toolbar(ActionButton("Include ready", () => SetIncluded(null, true)),
                ActionButton("Exclude all", () => SetIncluded(null, false)))));
        var right = Card(Stack(Heading("Selected input"), RustyUi.Inset(reviewItem), include, photoPanel, invoice));
        left.VerticalAlignment = right.VerticalAlignment = VerticalAlignment.Top;
        reviewBody.Children.Add(RustyUi.Pair(left, right, 820, 1.36));
        reviewBody.Children.Add(Card(Beside(Hint("Check the numbered folder name before confirming. Changed sources will be skipped."),
            ActionButton("Create copies…", CreateCopies, true))));
        return RecipePage(height =>
        {
            reviewedItems.MaxHeight = Math.Clamp(height - 340, 220, 740);
            before.Height = after.Height = Math.Clamp(height * .23, 120, 240);
        }, reviewStart, reviewStale, summary, reviewBody);
    }

    private void RefreshReviewState()
    {
        bool current = CurrentReview;
        reviewBody.Visibility = reviewSummary.Visibility = ShowIf(current);
        resumePreview.Visibility = ShowIf(current);
        reviewStart.Visibility = ShowIf(!current && revision == 0);
        reviewStale.Visibility = ShowIf(!current && revision != 0);
        UpdateDestination();
    }

    private void ClearReview()
    {
        revision = 0;
        previewSource = null;
        previewPaths = [];
        editedReview = false;
        extracted.Clear();
        reviewedItems.Items.Clear();
        filteredRows = previewRows = [];
        csvText.Text = "";
        ResetInspector();
        RefreshReviewState();
    }

    private static string DescribePlan(JsonElement data)
    {
        int count = data.GetProperty("count").GetInt32();
        string description = $"{count:N0} new copies  ·  {data.GetProperty("bytes").GetUInt64():N0} bytes before extras  ·  "
            + $"{data.GetProperty("rows").GetArrayLength() - count:N0} skipped  ·  {data.GetProperty("errors").GetInt32()} errors";
        int sidecars = data.GetProperty("sidecars").GetInt32();
        if (sidecars > 0) description += $"\n{sidecars:N0} text files with uncorrected extracted text";
        if (data.GetProperty("csv").GetString() is string csv) description += $"\nSpreadsheet: {csv}";
        if (data.GetProperty("zip").GetString() is string zip) description += $"\nUnencrypted archive: {zip}";
        if (data.GetProperty("tool").GetString() is string tool) description += $"\nOptional handoff: {tool}, only on request";
        return description;
    }

    private void ShowReview(JsonElement data, int selected)
    {
        plan = data;
        revision = data.GetProperty("revision").GetUInt64();
        previewRows = data.GetProperty("rows").EnumerateArray().ToArray();
        reviewStats.Text = DescribePlan(data);
        if (data.GetProperty("problem").GetString() is string issue) reviewStats.Text += "\n" + issue;
        csvActions.Visibility = ShowIf(data.GetProperty("csv").ValueKind == JsonValueKind.String);
        csvScroll.Visibility = Visibility.Collapsed;
        csvText.Text = "";
        RefreshReviewState();
        FilterReview(selected);
    }

    private void FilterReview(int selected)
    {
        reviewedItems.Items.Clear();
        ResetInspector();
        filteredRows = previewRows.Where(item =>
        {
            bool error = item.GetProperty("error").ValueKind != JsonValueKind.Null;
            bool included = item.GetProperty("include").GetBoolean();
            var search = reviewSearch.Text;
            if (!Value(item, "source").Contains(search, StringComparison.OrdinalIgnoreCase)
                && (error || !Value(item, "copy").Contains(search, StringComparison.OrdinalIgnoreCase))) return false;
            return reviewFilter.SelectedIndex switch
            {
                1 => error,
                2 => included,
                3 => !included && !error,
                _ => true
            };
        }).ToArray();
        reviewCount.Text = $"{filteredRows.Length:N0} of {previewRows.Length:N0} inputs shown  ·  Bulk actions apply to the whole queue";
        foreach (var item in filteredRows)
        {
            string original = Value(item, "source");
            string title = Path.GetFileName(original);
            int index = item.GetProperty("index").GetInt32();
            string? problem = item.GetProperty("error").GetString();
            string detail = problem != null ? $"Skipped  ·  {problem}"
                : item.GetProperty("include").GetBoolean() ? Value(item, "copy") : "Excluded";
            string originalSize = problem == null ? $"{item.GetProperty("before").GetUInt64():N0}" : "—";
            string proposedSize = problem == null ? $"{item.GetProperty("after").GetUInt64():N0}" : "—";
            var names = TwoLines(title, RustyUi.Cell(detail, muted: true));
            var labels = new Grid { Children = { names } };
            var row = RecipeRow(ReviewColumns(labels, originalSize, proposedSize),
                problem == null ? $"{original}. {detail}. {originalSize} to {proposedSize} bytes." : $"{original}. {detail}");
            var menu = new MenuFlyout();
            menu.Items.Add(RecipeMenu("Copy source path", () => CopyRecipeText(original)));
            menu.Items.Add(RecipeMenu("Show original", () => RevealInput(original)));
            if (problem != null) menu.Items.Add(RecipeMenu("Copy error", () => CopyRecipeText(problem)));
            else
            {
                bool included = item.GetProperty("include").GetBoolean();
                menu.Items.Add(RecipeMenu("Copy proposed name", () => CopyRecipeText(Value(item, "copy"))));
                menu.Items.Add(RecipeMenu(included ? "Exclude copy" : "Include copy", () => SetIncluded(index, !included)));
                var box = new CheckBox { IsChecked = included, MinWidth = 30, Width = 30, HorizontalAlignment = HorizontalAlignment.Left };
                AutomationProperties.SetName(box, $"Include {title}");
                box.Click += async (_, _) =>
                {
                    reviewedItems.SelectedItem = row;
                    await GuardAsync(() => SetIncluded(index, box.IsChecked == true));
                    box.IsChecked = included;
                };
                names.Margin = new(32, 0, 0, 0);
                labels.Children.Add(box);
            }
            row.ContextFlyout = menu;
            reviewedItems.Items.Add(row);
        }
        if (filteredRows.Length > 0)
        {
            reviewedItems.SelectedIndex = Math.Max(0, Array.FindIndex(filteredRows, item => item.GetProperty("index").GetInt32() == selected));
            reviewedItems.ScrollIntoView(reviewedItems.SelectedItem);
        }
        else reviewItem.Text = "No inputs match. Reset the filters to see every proposed change.";
    }

    private void ResetInspector()
    {
        inspectorVersion++;
        include.Visibility = photoPanel.Visibility = invoice.Visibility = Visibility.Collapsed;
        before.Source = after.Source = null;
        reviewItem.Text = "";
        SetFields(null);
    }

    private void SetFields(JsonElement? reading)
    {
        currentReading = null;
        date.Text = reading.HasValue ? Value(reading.Value, "date") : "";
        vendor.Text = reading.HasValue ? Value(reading.Value, "vendor") : "";
        number.Text = reading.HasValue ? Value(reading.Value, "number") : "";
        total.Text = reading.HasValue ? Value(reading.Value, "total") : "";
        rawText.Text = reading.HasValue ? Value(reading.Value, "text") : "";
        currentReading = reading;
        CheckFields();
    }

    private void CheckFields()
    {
        pendingFields = currentReading is JsonElement reading &&
            (date.Text != Value(reading, "date") || vendor.Text != Value(reading, "vendor")
            || number.Text != Value(reading, "number") || total.Text != Value(reading, "total"));
        reviewedItems.IsEnabled = reviewFilter.IsEnabled = reviewSearch.IsEnabled = include.IsEnabled = !pendingFields;
        bool invalidDate = date.Text.Length != 0 &&
            (!DateOnly.TryParseExact(date.Text, "yyyy-MM-dd", CultureInfo.InvariantCulture, DateTimeStyles.None, out var parsed) || parsed.Year < 1000);
        correctionHint.Text = invalidDate ? "Enter a real date as YYYY-MM-DD or clear the date to use Undated."
            : pendingFields ? "Apply or reset these fields before switching inputs or creating copies."
            : date.Text.Length == 0 ? "A blank date uses Undated." : "";
    }

    private void RestoreExtracted()
    {
        if (!extracted.TryGetValue(SelectedInput, out var values)) return;
        date.Text = values.Date;
        vendor.Text = values.Vendor;
        number.Text = values.Number;
        total.Text = values.Total;
        CheckFields();
    }

    private static async Task<BitmapImage> Bitmap(JsonElement data)
    {
        using var stream = new InMemoryRandomAccessStream();
        using (var writer = new DataWriter(stream))
        {
            writer.WriteBytes(data.GetProperty("png").GetBytesFromBase64());
            await writer.StoreAsync();
            writer.DetachStream();
        }
        stream.Seek(0);
        var image = new BitmapImage();
        await image.SetSourceAsync(stream);
        return image;
    }

    private async Task InspectInput()
    {
        ResetInspector();
        int index = SelectedInput;
        if (index < 0 || !CurrentReview) return;
        int version = inspectorVersion;
        var item = previewRows[index];
        reviewItem.Text = $"Original: {Value(item, "source")}";
        if (item.GetProperty("error").GetString() is string error)
        {
            reviewItem.Text += $"\n\nSkipped: {error}\nFix the input, remove it from Files, or adjust the recipe and preview again.";
            return;
        }
        include.IsChecked = item.GetProperty("include").GetBoolean();
        include.Visibility = Visibility.Visible;
        reviewItem.Text += $"\nProposed copy: {Value(item, "copy")}\n"
            + $"{item.GetProperty("before").GetUInt64():N0} → {item.GetProperty("after").GetUInt64():N0} bytes";
        if (item.GetProperty("collision").GetBoolean()) reviewItem.Text += "\nDuplicate name numbered automatically.";
        if (item.GetProperty("sidecar").GetString() is string sidecar) reviewItem.Text += $"\nText: {sidecar}";
        if (!item.GetProperty("photos").GetBoolean() && !item.GetProperty("reading").GetBoolean()) return;
        var detail = await CallAsync(new { op = "inspect", revision, index });
        if (version != inspectorVersion) return;
        var photos = detail.GetProperty("photos");
        if (photos.ValueKind == JsonValueKind.Array)
        {
            string Size(int i) => $"{photos[i].GetProperty("width").GetInt32():N0} × {photos[i].GetProperty("height").GetInt32():N0} px";
            var first = await Bitmap(photos[0]);
            var second = await Bitmap(photos[1]);
            if (version != inspectorVersion) return;
            before.Source = first;
            after.Source = second;
            beforeSize.Text = Size(0);
            afterSize.Text = Size(1);
            photoPanel.Visibility = Visibility.Visible;
        }
        if (detail.GetProperty("reading") is { ValueKind: JsonValueKind.Object } reading)
        {
            extracted.TryAdd(index, (Value(reading, "date"), Value(reading, "vendor"), Value(reading, "number"), Value(reading, "total")));
            SetFields(reading);
            invoice.Visibility = Visibility.Visible;
        }
    }

    private bool ReadyToReview()
    {
        if (!CurrentReview) { Notify("Preview the current inputs and steps first."); return false; }
        if (!pendingFields) return true;
        Notify("Apply or reset the invoice fields first.");
        return false;
    }

    private Task SetIncluded(int? index, bool value) => RecipeTask("Resolving output names…", async () =>
    {
        if (!ReadyToReview()) return;
        int selected = SelectedInput;
        try
        {
            var data = await CallAsync(new { op = "include", revision, index, include = value });
            editedReview = true;
            ShowReview(data, selected);
        }
        finally
        {
            int current = SelectedInput;
            if (current >= 0)
                include.IsChecked = previewRows[current].GetProperty("include").GetBoolean();
        }
    });

    private Task SaveFields() => RecipeTask("Applying invoice corrections…", async () =>
    {
        if (!pendingFields || !CurrentReview) return;
        int index = SelectedInput;
        var fields = new { date = date.Text, vendor = vendor.Text, number = number.Text, total = total.Text };
        var data = await CallAsync(new { op = "correct", revision, index, fields });
        editedReview = true;
        ShowReview(data, index);
        Notify("Updated proposed names, folders and register. Extracted text is unchanged.");
    });

    private Task ShowCsv() => RecipeTask("Building a spreadsheet preview…", async () =>
    {
        if (!ReadyToReview()) return;
        var csv = await CallAsync(new { op = "spreadsheet", revision });
        csvText.Text = csv.GetString() ?? "";
        csvScroll.Visibility = Visibility.Visible;
    });

    private async Task CopyCsv()
    {
        if (!ReadyToReview()) return;
        if (csvText.Text.Length == 0) await ShowCsv();
        await CopyRecipeText(csvText.Text);
    }

    private async Task<bool> ConfirmDestinations(JsonElement review)
    {
        if (hostDialog || hostClosing) return false;
        var files = review.GetProperty("files");
        var list = new ListView { MaxHeight = 225, SelectionMode = ListViewSelectionMode.None };
        AutomationProperties.SetName(list, "Planned output files in the new folder");
        foreach (var file in files.EnumerateArray())
        {
            string kind = Value(file, "kind");
            string path = Value(file, "path");
            var details = Stack(Text(path));
            string description = $"{kind}: {path}";
            if (file.GetProperty("source").GetString() is string source)
            {
                details.Children.Add(Hint($"From: {source}"));
                description += $"\nFrom: {source}";
            }
            list.Items.Add(RecipeRow(Stack(RustyUi.Badge(kind), details), description));
        }
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Create these copies?",
            PrimaryButtonText = "Create copies", CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close,
            Content = Stack(Text(Value(review, "folder")), Hint(DescribePlan(plan)), list,
                Hint("If this folder name is taken, review the destination again. No file will be replaced, no app opened and nothing sent. Changed inputs will be skipped. CSV and ZIP include only completed copies."))
        };
        hostDialog = true;
        try { return await dialog.ShowAsync() == ContentDialogResult.Primary; }
        finally { hostDialog = false; }
    }

    private Task CreateCopies() => RecipeTask("Checking the preview and destination…", async () =>
    {
        if (!ReadyToReview()) return;
        if (plan.GetProperty("problem").GetString() is string problem) { Notify(problem, InfoBarSeverity.Warning); return; }
        if (destination.Length == 0 && !await PickDestination()) return;
        ClearHandoff();
        var review = await CallAsync(new { op = "prepare", revision, recipe = workflow, paths = inputs.ToArray(), parent = destination });
        if (!await ConfirmDestinations(review))
        {
            await CallAsync(new { op = "cancel" });
            return;
        }
        var report = await RunJob(new { op = "run", token = review.GetProperty("token").GetUInt64() });
        if (!report.GetProperty("cancelled").GetBoolean() && report.GetProperty("retry").GetArrayLength() == 0
            && report.GetProperty("errors").GetArrayLength() == 0) editedReview = false;
        AddReport(report);
        GoTo(3);
    });
}
