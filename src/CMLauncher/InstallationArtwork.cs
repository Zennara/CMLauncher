using System.IO;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace CMLauncher;

internal static class InstallationArtwork
{
    // This existing saved key also identifies rock in the native launcher.
    public const string DefaultKey = "Rock.png";
    private static readonly DrawingImage DefaultImage = MakeDefault();

    public static ImageSource For(string? key)
    {
        if (string.IsNullOrWhiteSpace(key) || key != Path.GetFileName(key))
            return DefaultImage;

        var file = Path.Combine(InstallationService.GetBlocksAssetsPath(), key);
        if (!File.Exists(file))
            return DefaultImage;
        try
        {
            var bitmap = new BitmapImage();
            bitmap.BeginInit();
            bitmap.UriSource = new Uri(file, UriKind.Absolute);
            bitmap.CacheOption = BitmapCacheOption.OnLoad;
            bitmap.EndInit();
            bitmap.Freeze();
            return bitmap;
        }
        catch (Exception error) when (error is IOException or NotSupportedException
            or InvalidOperationException or FormatException or UnauthorizedAccessException)
        {
            return DefaultImage;
        }
    }

    private static DrawingImage MakeDefault()
    {
        var faces = new DrawingGroup();
        using (var draw = faces.Open())
        {
            draw.DrawGeometry(Brushes.LightSlateGray, null, Geometry.Parse("M 1,9 L 16,1 31,9 16,17 Z"));
            draw.DrawGeometry(Brushes.SlateGray, null, Geometry.Parse("M 1,10 L 15.5,18 15.5,31 1,23 Z"));
            draw.DrawGeometry(Brushes.DarkSlateGray, null, Geometry.Parse("M 16.5,18 L 31,10 31,23 16.5,31 Z"));
        }
        var image = new DrawingImage(faces);
        image.Freeze();
        return image;
    }
}
