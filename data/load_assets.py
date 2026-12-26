import requests
import os
league = "Conquerors%20of%20Wraeclast"
ref_endpoint = f"https://poe.ninja/poe2/api/economy/exchange/current/overview?league={league}&type="
types = ["Currency", "Fragments", "Abyss", "Essences", "SoulCores", "Idols", "Runes", "Ritual", "Expedition", "Delirium", "Breach", "Verisium", "Forgemarks"]

asset_endpoint = "https://assets.poe.ninja/poe2/items/"

DESTINATION_FOLDER = "data/assets/"

def get_asset_urls(reponse_data):
    asset_urls = {}
    for item in reponse_data['items']:
        asset_urls[item['name']] = item['image']

    return asset_urls

def load_assets(asset_urls, session, category):
    for name, url in asset_urls.items():
        response = session.get(url)
        if response.status_code == 200:
            with open(f"{DESTINATION_FOLDER}/{category}/{name}.webp", "wb") as f:
                f.write(response.content)
        else:
            print(f"Failed to download asset for {name}: {response.status_code}")


with requests.Session() as session:
    for type in types:
        response = session.get(ref_endpoint + type)
        os.mkdir(os.path.join(DESTINATION_FOLDER, type))
        if response.status_code == 200:
            data = response.json()
            asset_urls = get_asset_urls(data)
            if any(name for name in asset_urls.keys() if not os.path.isfile(f"{DESTINATION_FOLDER}/{type}/{name}.webp")):
                load_assets(asset_urls, session, type)
            else:
                print(f"All assets for {type} already exist.")
        else:
            print(f"Failed to fetch data for {type}: {response.status_code}")
